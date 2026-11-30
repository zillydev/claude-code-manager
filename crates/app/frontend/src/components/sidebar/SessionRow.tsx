import type { Dispatch, SetStateAction } from "react";
import { CircleCheck, Ellipsis, StickyNote } from "lucide-react";
import type { SessionSummary } from "../../types";
import Spinner from "../Spinner";
import Dropdown, { menuItemClass, ConfirmMenuItem, hoverRevealClass } from "../Dropdown";
import ProviderIcon from "../ProviderIcon";
import TagChip from "../TagChip";
import { providerName } from "../../lib/provider";
import { entryTags, sessionLines, sessionTitle, tagColor, type SessionMeta } from "../../lib/sessionMeta";
import { sessionUpdatedAt } from "../../lib/sessions";
import { showsUnread } from "../../lib/sessionStatus";
import { deleteLabels } from "../../lib/stopPrompt";
import type { LiveActivity } from "../../hooks/useActivity";
import { sessionRowMarks } from "../../lib/sessionRow";

/** What a row's ⋯ menu and its right-click menu both offer for one session. */
export interface RowActions {
  rename: (s: SessionSummary) => void;
  editTags: (s: SessionSummary) => void;
  editNote: (s: SessionSummary) => void;
  copyLink: (id: string) => void;
}

/** The inline alias field while this row is being renamed. */
export interface RowRename {
  draft: string;
  setDraft: (v: string) => void;
  save: () => void;
  cancel: () => void;
}

interface Props {
  s: SessionSummary;
  meta: SessionMeta;
  activeId: string | null;
  windowFocused: boolean;
  act: LiveActivity | undefined;
  picked: boolean;
  /** The hovered row's source or one of its forks/copies. */
  related: boolean;
  renaming: RowRename | null;
  linkCopied: boolean;
  deleting: boolean;
  forks: SessionSummary[] | undefined;
  copies: SessionSummary[] | undefined;
  byId: Map<string, SessionSummary>;
  actions: RowActions;
  onContextMenu: (e: React.MouseEvent) => void;
  setHoveredId: Dispatch<SetStateAction<string | null>>;
  /** ⌘-click (`toggle`) or ⇧-click on the row. */
  onPick: (toggle: boolean) => void;
  /** A plain click on the row. */
  onOpen: () => void;
  onSelect: (s: SessionSummary) => void;
  onViewTree: (s: SessionSummary) => void;
  onDelete: () => Promise<void>;
}

export default function SessionRow({
  s,
  meta,
  activeId,
  windowFocused,
  act,
  picked,
  related,
  renaming,
  linkCopied,
  deleting,
  forks,
  copies,
  byId,
  actions,
  onContextMenu,
  setHoveredId,
  onPick,
  onOpen,
  onSelect,
  onViewTree,
  onDelete,
}: Props) {
  // A linked session by the name its own row shows, or a short id when it is not listed.
  const nameIn = (linked: SessionSummary | undefined, id: string) =>
    linked ? sessionTitle(meta, linked.id, linked.title) : id.slice(0, 8);
  const entry = meta.sessions[s.id];
  const { name, prompt } = sessionLines(meta, s);
  const indicator = act?.indicator ?? "idle";
  const running = indicator === "running";
  const unread = showsUnread(indicator, s.id === activeId, windowFocused);
  return (
    <div
      {...sessionRowMarks(s.id, activeId)}
      onContextMenu={onContextMenu}
      onMouseEnter={() => setHoveredId(s.id)}
      onMouseLeave={() => setHoveredId((h) => (h === s.id ? null : h))}
      // Every row carries the 3px rail (transparent when inactive) so
      // selecting one never shifts its content sideways.
      className={`relative flex group border-b border-[var(--color-border)] border-l-[3px] hover:bg-[var(--color-surface-hover)] transition-colors ${
        activeId === s.id
          ? "border-l-[var(--color-accent)]"
          : "border-l-transparent"
      } ${
        related
          ? "ring-1 ring-inset ring-[var(--color-accent)]"
          : ""
      }`}
      // Accent tint, not surface-hover, so a selected row stays distinct from a hovered one; inline so it wins
      // over :hover.
      style={
        activeId === s.id || picked
          ? {
              backgroundColor: `color-mix(in srgb, var(--color-accent) ${activeId === s.id ? 16 : 9}%, transparent)`,
            }
          : undefined
      }
    >
      {picked ? (
        /* The running/unread dot's gutter: a selection is brief, and the dot is back once it ends. */
        <CircleCheck
          size={12}
          strokeWidth={2.5}
          className="absolute left-0.5 top-2.5 text-[var(--color-accent)]"
          aria-label="Selected"
        />
      ) : (running || unread) && (
        /* In the row's reserved left gutter (pl-4), centred on the first line: py-2 + half a 16px line, less half
           the dot. */
        <span
          className={`absolute left-1.5 top-3 h-1.5 w-1.5 rounded-full ${
            running ? "bg-green-500 animate-pulse" : "bg-[var(--color-accent)]"
          }`}
          title={
            running
              ? `${providerName(s.provider)} is working in this session`
              : "Unread — new since you last opened it"
          }
        />
      )}
      {renaming ? (
        /* Inline alias input (an input can't live inside the row button) */
        <div className="flex-1 pl-4 pr-3 py-2 min-w-0 flex items-center gap-2">
          <input
            autoFocus
            value={renaming.draft}
            onChange={(e) => renaming.setDraft(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                e.preventDefault();
                renaming.save();
              } else if (e.key === "Escape") {
                e.preventDefault();
                renaming.cancel();
              }
            }}
            onBlur={renaming.cancel}
            placeholder="Alias (leave empty to clear)"
            className="w-full bg-[var(--color-bg)] text-[var(--color-text)] text-sm px-1.5 py-1 rounded border border-[var(--color-accent)] outline-none"
          />
        </div>
      ) : (
      /* Main clickable area */
      <button
        // ⇧-click would otherwise also select the page's text between the two rows.
        onMouseDown={(e) => e.shiftKey && e.preventDefault()}
        onClick={(e) => {
          if (e.metaKey || e.shiftKey) onPick(e.metaKey);
          else onOpen();
        }}
        className="flex-1 text-left pl-4 pr-3 py-2 min-w-0"
      >
          <div className="flex items-center justify-between">
            <span className="flex items-center gap-1 min-w-0 text-xs font-medium text-[var(--color-accent)]">
              <ProviderIcon provider={s.provider} />
              <span className="truncate">{s.project_label}</span>
            </span>
            <span className="text-[10px] text-[var(--color-text-dim)] ml-2 shrink-0" data-clock={linkCopied ? undefined : ""}>
              {linkCopied ? "link copied ✓" : relativeTime(sessionUpdatedAt(s, act?.at))}
            </span>
          </div>
          {/* dir="auto" takes each line's direction from its text, so a right-to-left name is cut at its end, not its start. */}
          <div
            dir="auto"
            className={`text-sm text-[var(--color-text)] truncate mt-0.5 ${
              unread ? "font-semibold" : ""
            }`}
          >
            {name}
          </div>
          {prompt && (
            <div dir="auto" className="text-[11px] text-[var(--color-text-dim)] truncate">
              › {prompt}
            </div>
          )}
          <div className="flex items-center gap-2 text-[10px] text-[var(--color-text-dim)] mt-0.5">
            <span>{compactTokens(s.total_tokens)}</span>
            {s.git_branch && (
              <span className="text-[var(--color-accent)] opacity-70">
                {s.git_branch}
              </span>
            )}
            {forks && (
              <span
                onClick={(e) => {
                  e.stopPropagation();
                  onViewTree(s);
                }}
                className="text-[var(--color-accent)] opacity-80 cursor-pointer hover:opacity-100"
                title={`${forks.length} session(s) forked from this — view tree`}
              >
                ⑂ {forks.length}
              </span>
            )}
            {copies && (
              <span
                onClick={(e) => {
                  e.stopPropagation();
                  onViewTree(s);
                }}
                className="text-[var(--color-accent)] opacity-80 cursor-pointer hover:opacity-100"
                title={`${copies.length} session(s) copied from this — view tree`}
              >
                ⧉ {copies.length}
              </span>
            )}
            {entry?.note && (
              <span title={entry.note} className="shrink-0 inline-flex">
                <StickyNote size={11} strokeWidth={1.75} />
              </span>
            )}
          </div>
          {entryTags(entry).length > 0 && (
            <div className="mt-1 flex flex-wrap gap-1">
              {entryTags(entry).map((name) => (
                <TagChip key={name} name={name} color={tagColor(meta, name)} />
              ))}
            </div>
          )}
          {s.forked_from && (
            <div className="mt-1">
              <span
                onClick={(e) => {
                  e.stopPropagation();
                  const src = byId.get(s.forked_from!);
                  if (src) onSelect(src);
                }}
                title={
                  byId.has(s.forked_from)
                    ? "Forked from this session — click to open"
                    : `Forked from ${s.forked_from} (not in list)`
                }
                className={`inline-flex max-w-full items-center gap-1 truncate text-[10px] px-1.5 py-0.5 rounded border border-[var(--color-border)] text-[var(--color-text-dim)] ${
                  byId.has(s.forked_from)
                    ? "hover:border-[var(--color-accent)] hover:text-[var(--color-accent)] cursor-pointer"
                    : "opacity-60"
                }`}
              >
                ⮌ from {nameIn(byId.get(s.forked_from), s.forked_from)}
              </span>
            </div>
          )}
          {s.copied_from && (
            <div className="mt-1">
              <span
                onClick={(e) => {
                  e.stopPropagation();
                  const src = byId.get(s.copied_from!);
                  if (src) onSelect(src);
                }}
                title={
                  byId.has(s.copied_from)
                    ? "History copied from this session — click to open"
                    : `Copied from ${s.copied_from} (not in list)`
                }
                className={`inline-flex max-w-full items-center gap-1 truncate text-[10px] px-1.5 py-0.5 rounded border border-[var(--color-border)] text-[var(--color-text-dim)] ${
                  byId.has(s.copied_from)
                    ? "hover:border-[var(--color-accent)] hover:text-[var(--color-accent)] cursor-pointer"
                    : "opacity-60"
                }`}
              >
                ⮌ copied from {nameIn(byId.get(s.copied_from), s.copied_from)}
                {s.copied_overlap != null && ` · ${s.copied_overlap} shared`}
              </span>
            </div>
          )}
        </button>
      )}

      {/* Per-row ⋯ menu: Rename / Tags / Note / Delete */}
      {!renaming && (
      <div className={`flex items-center shrink-0 pr-1.5 transition-opacity ${deleting ? "visible opacity-100" : hoverRevealClass}`}>
          <Dropdown
            trigger={deleting ? <Spinner /> : <Ellipsis size={14} />}
            title="Session actions"
            align="right"
            disabled={deleting}
            triggerClassName="flex items-center px-1.5 py-0.5 rounded text-[var(--color-text-dim)] hover:text-[var(--color-accent)] hover:bg-[var(--color-surface-hover)]"
          >
            {(close) => (
              <>
                <button
                  role="menuitem"
                  className={menuItemClass}
                  onClick={(e) => {
                    e.stopPropagation();
                    close();
                    actions.rename(s);
                  }}
                >
                  Rename
                </button>
                <button
                  role="menuitem"
                  className={menuItemClass}
                  onClick={(e) => {
                    e.stopPropagation();
                    close();
                    actions.editTags(s);
                  }}
                >
                  Tags…
                </button>
                <button
                  role="menuitem"
                  className={menuItemClass}
                  onClick={(e) => {
                    e.stopPropagation();
                    close();
                    actions.editNote(s);
                  }}
                >
                  Note…
                </button>
                <button
                  role="menuitem"
                  className={menuItemClass}
                  onClick={(e) => {
                    e.stopPropagation();
                    close();
                    actions.copyLink(s.id);
                  }}
                >
                  Copy link
                </button>
                <ConfirmMenuItem
                  label={deleteLabels([s]).idle}
                  confirmLabel={deleteLabels([s]).armed}
                  title={deleteLabels([s]).title}
                  close={close}
                  onConfirm={onDelete}
                />
              </>
            )}
          </Dropdown>
        </div>
      )}
    </div>
  );
}

export function relativeTime(epochSecs: number): string {
  const now = Math.floor(Date.now() / 1000);
  const diff = now - epochSecs;
  if (diff < 60) return `${diff}s`;
  if (diff < 3600) return `${Math.floor(diff / 60)}m`;
  if (diff < 86400) return `${Math.floor(diff / 3600)}h`;
  return `${Math.floor(diff / 86400)}d`;
}

function compactTokens(n: number): string {
  if (n < 1000) return `${n} tok`;
  if (n < 1_000_000) return `${Math.floor(n / 1000)}k tok`;
  return `${(n / 1_000_000).toFixed(1)}M tok`;
}
