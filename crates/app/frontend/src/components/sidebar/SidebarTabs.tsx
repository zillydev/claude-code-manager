import { SquareTerminal, Bookmark, FolderOpen, Search } from "lucide-react";
import { openBadge, type OpenSession } from "../../lib/openSessions";

export type SidebarTab = "sessions" | "bookmarks" | "find" | "open";

/** Obsidian-style icon tabs over the sidebar's panes; the Open tab badges what runs in a terminal. */
export default function SidebarTabs({
  tab,
  onTabChange,
  openRows,
}: {
  tab: SidebarTab;
  onTabChange: (t: SidebarTab) => void;
  openRows: OpenSession[];
}) {
  const badge = openBadge(openRows);
  return (
    <div className="flex items-center gap-1 px-2 py-1.5 border-b border-[var(--color-border)]">
      {(
        [
          ["sessions", FolderOpen, "Sessions (⌘1)"],
          ["bookmarks", Bookmark, "Bookmarks (⌘2) — every flagged message"],
          ["find", Search, "Find (⌘3 / ⌘⇧F) — search all sessions"],
          ["open", SquareTerminal, "Open (⌘4) — sessions running in a terminal"],
        ] as const
      ).map(([t, Icon, title]) => (
        <button
          key={t}
          onClick={() => onTabChange(t)}
          title={t === "open" && badge ? openTabTitle(badge.count, openRows.filter((r) => r.working).length) : title}
          className={`relative flex-1 flex items-center justify-center px-2 py-1.5 rounded ${
            tab === t
              ? "bg-[var(--color-surface-hover)] text-[var(--color-accent)]"
              : "text-[var(--color-text-dim)] hover:text-[var(--color-text)] hover:bg-[var(--color-surface-hover)]"
          }`}
        >
          <Icon size={15} strokeWidth={1.75} />
          {t === "open" && badge && (
            <span
              className={`absolute top-0.5 left-1/2 ml-1.5 min-w-3.5 h-3.5 px-1 rounded-full text-[9px] leading-3.5 font-semibold tabular-nums text-center ${
                badge.working
                  ? "bg-green-500 text-white"
                  : "bg-[var(--color-border)] text-[var(--color-text)]"
              }`}
            >
              {badge.label}
            </span>
          )}
        </button>
      ))}
    </div>
  );
}

/** The Open tab's tooltip with its numbers. */
function openTabTitle(count: number, working: number): string {
  const sessions = `${count} session${count === 1 ? "" : "s"} running in a terminal`;
  return `Open (⌘4) — ${sessions}${working > 0 ? `, ${working} working` : ""}`;
}
