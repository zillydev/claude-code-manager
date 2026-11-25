import { useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Clock, Layers, X } from "lucide-react";
import type { DateRange, Provider } from "../types";
import { PROVIDERS } from "../lib/provider";
import ProviderIcon from "./ProviderIcon";
import type { SessionMeta } from "../lib/sessionMeta";
import { archivedTags } from "../lib/sessionMeta";
import { matchProjectGroups, matches, type ProjectGroup } from "../lib/filterMatch";
import { pinSelected } from "../lib/filterRows";
import Dropdown, { menuItemClass } from "./Dropdown";
import FilterMenu, { type MenuItem } from "./FilterMenu";
import TagChip from "./TagChip";

// Zed's mark, from Simple Icons (CC0). The widened viewBox gives it the inner margin lucide icons have.
function ZedLogo({ size }: { size: number }) {
  return (
    <svg width={size} height={size} viewBox="-2 -2 28 28" fill="currentColor" aria-hidden="true">
      <path d="M2.25 1.5a.75.75 0 0 0-.75.75v16.5H0V2.25A2.25 2.25 0 0 1 2.25 0h20.095c1.002 0 1.504 1.212.795 1.92L10.764 14.298h3.486V12.75h1.5v1.922a1.125 1.125 0 0 1-1.125 1.125H9.264l-2.578 2.578h11.689V9h1.5v9.375a1.5 1.5 0 0 1-1.5 1.5H5.185L2.562 22.5H21.75a.75.75 0 0 0 .75-.75V5.25H24v16.5A2.25 2.25 0 0 1 21.75 24H1.655C.653 24 .151 22.788.86 22.08L13.19 9.75H9.75v1.5h-1.5V9.375A1.125 1.125 0 0 1 9.375 8.25h5.314l2.625-2.625H5.625V15h-1.5V5.625a1.5 1.5 0 0 1 1.5-1.5h13.19L21.438 1.5z" />
    </svg>
  );
}

/** "" lists both CLIs' sessions. */
export type ProviderFilter = Provider | "";

const PROVIDER_LABELS: Record<ProviderFilter, string> = {
  "": "All providers",
  claude: "Claude Code",
  agy: "Antigravity (agy)",
};

const TIME_LABELS: Record<DateRange, string> = {
  all: "All time",
  today: "Today",
  week: "This week",
  month: "This month",
};

interface Props {
  groups: ProjectGroup[];
  /** "" | `name:<name>` | `dir:<cwd>` — the sidebar's project filter value. */
  project: string;
  setProject: (v: string) => void;
  /** The one folder the project filter names, or null; the Zed button shows only for one. */
  projectCwd: string | null;
  dateRange: DateRange;
  setDateRange: (v: DateRange) => void;
  provider: ProviderFilter;
  setProvider: (v: ProviderFilter) => void;
  tagFilter: Set<string>;
  setTagFilter: (f: (prev: Set<string>) => Set<string>) => void;
  meta: SessionMeta;
  onManageTags: () => void;
  shortenPath: (p: string) => string;
}

/** The sidebar's project / tags / time / provider filters: themed `Dropdown`s over a `FilterMenu`, stretched across
 *  the row. Time and provider are rare, so each is an icon that goes accent when it narrows the list. */
export default function SessionFilters({
  groups,
  project,
  setProject,
  projectCwd,
  dateRange,
  setDateRange,
  provider,
  setProvider,
  tagFilter,
  setTagFilter,
  meta,
  onManageTags,
  shortenPath,
}: Props) {
  const [showArchived, setShowArchived] = useState(false);
  const [zedError, setZedError] = useState<string | null>(null);
  useEffect(() => setZedError(null), [projectCwd]);
  const openInZed = (dir: string) => {
    setZedError(null);
    invoke("open_in_zed", { dir }).catch((e) => setZedError(String(e).split(dir).join(shortenPath(dir))));
  };
  const anyActive = project !== "" || dateRange !== "all" || provider !== "" || tagFilter.size > 0;

  const projectLabel = useMemo(() => {
    if (project.startsWith("name:")) return project.slice(5);
    if (project.startsWith("dir:")) return shortenPath(project.slice(4));
    return "All projects";
  }, [project, shortenPath]);

  const triggerClass = (active: boolean, sizing: string) =>
    `text-xs px-1.5 py-1 rounded border outline-none ${sizing} ${
      active
        ? "border-[var(--color-accent)] text-[var(--color-accent)]"
        : "border-[var(--color-border)] text-[var(--color-text)] bg-[var(--color-bg)]"
    }`;
  const iconTriggerClass = (active: boolean) =>
    `flex items-center shrink-0 px-1 py-1 rounded border ${
      active
        ? "border-[var(--color-accent)] text-[var(--color-accent)]"
        : "border-[var(--color-border)] text-[var(--color-text-dim)] bg-[var(--color-bg)]"
    }`;

  const projectItems = (query: string, close: () => void): MenuItem[] => {
    const out: MenuItem[] = [];
    if (!query.trim()) {
      out.push({
        key: "__all__",
        node: "All projects",
        selected: project === "",
        onSelect: () => {
          setProject("");
          close();
        },
      });
    }
    for (const g of matchProjectGroups(groups, query)) {
      // A name with several directories expands to per-directory rows — the
      // collision rule the old <select> used.
      if (g.cwds.length > 1) {
        g.cwds.forEach((c) => {
          out.push({
            key: `dir:${c}`,
            node: shortenPath(c),
            title: c,
            section: g.name,
            selected: project === `dir:${c}`,
            onSelect: () => {
              setProject(`dir:${c}`);
              close();
            },
          });
        });
      } else {
        out.push({
          key: `name:${g.name}`,
          node: g.name,
          title: g.cwds[0],
          selected: project === `name:${g.name}`,
          onSelect: () => {
            setProject(`name:${g.name}`);
            close();
          },
        });
      }
    }
    return pinSelected(out);
  };

  const tagItems = (query: string): MenuItem[] => {
    const toggle = (name: string) =>
      setTagFilter((prev) => {
        const next = new Set(prev);
        if (next.has(name)) next.delete(name);
        else next.add(name);
        return next;
      });
    const hit = (t: { name: string }) => matches(t.name, query);
    const row = (t: (typeof meta.tags)[number], section?: string): MenuItem => ({
      key: t.name,
      node: <TagChip name={t.name} color={t.color} />,
      section,
      selected: tagFilter.has(t.name),
      className: t.archived ? "opacity-60" : undefined,
      // Toggling keeps the menu open: tag filtering is any-of, so you usually
      // pick more than one.
      onSelect: () => toggle(t.name),
    });
    // Pinned block: the selected tags, in tag order, archived or not (which is
    // also how a selected archived tag stays reachable without revealing the
    // archived section).
    // Live: selecting pins at once, deselecting unpins at once. FilterMenu
    // keeps its cursor on the item across the reorder.
    const isPinned = (t: { name: string }) => tagFilter.has(t.name);
    const pin = meta.tags.filter((t) => isPinned(t) && hit(t));
    const active = meta.tags.filter((t) => !isPinned(t) && !t.archived && hit(t));
    const archived = meta.tags.filter(
      (t) => !isPinned(t) && t.archived && hit(t) && showArchived,
    );
    return [
      ...pin.map((t) => row(t)),
      ...active.map((t, i) => ({
        ...row(t),
        divider: i === 0 && pin.length > 0,
      })),
      ...archived.map((t) => row(t, "Archived")),
    ];
  };

  return (
    <>
      {/* One unit, so a narrow sidebar never wraps the Zed button away from the project it opens. */}
      <div className="flex items-center gap-1 min-w-0">
        <Dropdown
          fullWidth
          trigger={projectLabel}
          title="Filter by project"
          // Narrower beside the Zed button, which would otherwise push the row onto two lines.
          triggerClassName={triggerClass(project !== "", `truncate ${projectCwd ? "max-w-[5.5rem]" : "max-w-40"}`)}
        >
          {(close) => (
            <FilterMenu
              close={close}
              search={{ placeholder: "Filter projects…" }}
              empty="No projects match"
              items={(q) => projectItems(q, close)}
            />
          )}
        </Dropdown>
        {projectCwd && (
          <button
            onClick={() => openInZed(projectCwd)}
            title={`Open ${shortenPath(projectCwd)} in Zed`}
            aria-label="Open in Zed"
            className="flex items-center shrink-0 px-1 py-1 rounded border border-[var(--color-border)] bg-[var(--color-bg)] text-[var(--color-text-dim)] hover:border-[var(--color-accent)] hover:text-[var(--color-accent)]"
          >
            <ZedLogo size={14} />
          </button>
        )}
      </div>

      <Dropdown
        fullWidth
        onOpenChange={(o) => {
          if (o) setShowArchived(false);
        }}
        trigger={tagFilter.size > 0 ? `Tags · ${tagFilter.size}` : "Tags"}
        title="Filter by tag"
        triggerClassName={triggerClass(tagFilter.size > 0, "shrink-0 whitespace-nowrap")}
      >
        {(close) => (
          <FilterMenu
            close={close}
            search={{ placeholder: "Filter tags…" }}
            empty={meta.tags.length === 0 ? "No tags yet" : "No tags match"}
            items={tagItems}
            footer={
              <>
                {archivedTags(meta).length > 0 && (
                  <button
                    role="menuitem"
                    className={`${menuItemClass} text-[var(--color-text-dim)]`}
                    onClick={(e) => {
                      e.stopPropagation();
                      setShowArchived((v) => !v);
                    }}
                  >
                    {showArchived
                      ? "Hide archived"
                      : `Show archived (${archivedTags(meta).length})`}
                  </button>
                )}
                <button
                  role="menuitem"
                  className={`${menuItemClass} mt-1 border-t border-[var(--color-border)] pt-1.5 text-[var(--color-accent)]`}
                  onClick={(e) => {
                    e.stopPropagation();
                    close();
                    onManageTags();
                  }}
                >
                  Manage tags…
                </button>
              </>
            }
          />
        )}
      </Dropdown>

      {/* Time is the rarely-used one, so it costs an icon rather than a
          full-width control — which is also what stops this row wrapping in a
          narrow sidebar. */}
      <Dropdown
        fullWidth
        trigger={<Clock size={14} strokeWidth={1.75} />}
        title={`Time: ${TIME_LABELS[dateRange]}`}
        triggerClassName={iconTriggerClass(dateRange !== "all")}
      >
        {(close) => (
          <FilterMenu
            close={close}
            empty="—"
            items={() =>
              (Object.keys(TIME_LABELS) as DateRange[]).map((k) => ({
                key: k,
                node: TIME_LABELS[k],
                selected: dateRange === k,
                onSelect: () => {
                  setDateRange(k);
                  close();
                },
              }))
            }
          />
        )}
      </Dropdown>

      <Dropdown
        fullWidth
        trigger={
          provider ? <ProviderIcon provider={provider} size={14} /> : <Layers size={14} strokeWidth={1.75} aria-hidden="true" />
        }
        title={`Provider: ${PROVIDER_LABELS[provider]}`}
        triggerClassName={iconTriggerClass(provider !== "")}
      >
        {(close) => (
          <FilterMenu
            close={close}
            empty="—"
            items={() =>
              (["", ...PROVIDERS] as ProviderFilter[]).map((k) => ({
                key: k || "__all__",
                node: (
                  <span className="flex items-center gap-1.5">
                    {k ? <ProviderIcon provider={k} /> : <Layers size={12} strokeWidth={1.75} aria-hidden="true" />}
                    {PROVIDER_LABELS[k]}
                  </span>
                ),
                selected: provider === k,
                onSelect: () => {
                  setProvider(k);
                  close();
                },
              }))
            }
          />
        )}
      </Dropdown>

      {anyActive && (
        <button
          onClick={() => {
            setProject("");
            setDateRange("all");
            setProvider("");
            setTagFilter(() => new Set());
          }}
          title="Clear all filters"
          aria-label="Clear all filters"
          className="flex items-center shrink-0 px-1 py-1 rounded text-[var(--color-text-dim)] hover:text-[var(--color-accent)] hover:bg-[var(--color-surface-hover)]"
        >
          <X size={14} strokeWidth={2} />
        </button>
      )}
      {zedError && (
        <div role="alert" className="basis-full text-[10px] text-[var(--color-error)] break-words">
          {zedError}
        </div>
      )}
    </>
  );
}
