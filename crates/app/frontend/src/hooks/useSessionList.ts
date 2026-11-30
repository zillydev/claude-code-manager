import { useEffect, useMemo, useRef, useState } from "react";
import type { SessionSummary, SortField, SortDir, DateRange } from "../types";
import type { ProviderFilter } from "../components/SessionFilters";
import type { LiveActivity } from "./useActivity";
import { useConfig } from "./useConfig";
import { menuGroups, projectExists, projectGroups } from "../lib/filterMatch";
import {
  matchesSessionName,
  matchesTagFilter,
  pruneTagFilter,
  sessionTitle,
  type SessionMeta,
} from "../lib/sessionMeta";
import { sessionUpdatedAt } from "../lib/sessions";

/** The sidebar's filters and sort, and the session list they produce. */
export function useSessionList(
  sessions: SessionSummary[],
  meta: SessionMeta,
  activity: Map<string, LiveActivity>,
) {
  const { config, loaded: configLoaded } = useConfig();
  const [textFilter, setTextFilter] = useState("");
  // One project/directory filter: "" | "name:<basename>" | "dir:<cwd>".
  const [filter, setFilter] = useState<string>("");
  const [dateRange, setDateRange] = useState<DateRange>("all");
  const [providerFilter, setProviderFilter] = useState<ProviderFilter>("");
  const [tagFilter, setTagFilter] = useState<Set<string>>(new Set());
  // Keep the filter inside the registry. A tag deleted or renamed in Manage
  // Tags — here or in another window — would otherwise leave a name selected
  // that matches nothing, emptying the list with its row gone from the menu.
  // pruneTagFilter returns the same Set when nothing changed, so this is a
  // no-op re-render in the common case.
  useEffect(() => {
    setTagFilter((prev) => pruneTagFilter(prev, meta.tags));
  }, [meta.tags]);

  const [sortField, setSortField] = useState<SortField>("updated");
  const [sortDir, setSortDir] = useState<SortDir>("desc");

  const groups = useMemo(() => projectGroups(sessions), [sessions]);
  // What the project menu offers: only the filtered provider's projects, plus the one already picked.
  const projectMenuGroups = useMemo(
    () =>
      providerFilter
        ? menuGroups(groups, projectGroups(sessions.filter((s) => s.provider === providerFilter)), filter)
        : groups,
    [groups, sessions, providerFilter, filter],
  );

  // Launch-only default project (Settings). Applied once, after BOTH the config
  // and the session list exist: the value is only meaningful against real
  // projects, and one whose sessions are gone must not silently empty the list.
  const didInitProject = useRef(false);
  useEffect(() => {
    if (!configLoaded || didInitProject.current || sessions.length === 0) return;
    didInitProject.current = true;
    const d = config.ui.defaultProject;
    if (d && projectExists(d, groups)) setFilter(d);
  }, [configLoaded, sessions.length, config.ui.defaultProject, groups]);

  // The concrete cwd implied by the current project filter, if any.
  const selectedCwd = useMemo(() => {
    if (filter.startsWith("dir:")) return filter.slice(4);
    if (filter.startsWith("name:")) {
      const g = groups.find((x) => x.name === filter.slice(5));
      return g && g.cwds.length === 1 ? g.cwds[0] : null;
    }
    return null;
  }, [filter, groups]);

  const now = Math.floor(Date.now() / 1000);

  const filtered = useMemo(() => {
    return sessions.filter((s) => {
      // Project / directory filter (one selector).
      if (filter.startsWith("name:") && s.project_label !== filter.slice(5)) return false;
      if (filter.startsWith("dir:") && s.cwd !== filter.slice(4)) return false;
      if (providerFilter && s.provider !== providerFilter) return false;
      // Tag filter (any-of): only sessions carrying at least one selected tag.
      if (!matchesTagFilter(meta.sessions[s.id], tagFilter)) return false;
      // Date range — by last conversation turn, not raw file mtime.
      const epoch = sessionUpdatedAt(s, activity.get(s.id)?.at);
      if (dateRange === "today" && now - epoch > 86400) return false;
      if (dateRange === "week" && now - epoch > 604800) return false;
      if (dateRange === "month" && now - epoch > 2592000) return false;
      // Text filter: match either name the row shows (alias AND claude's) or the
      // project locally, plus deep search hits.
      if (textFilter.trim()) {
        const q = textFilter.toLowerCase();
        const localMatch =
          s.project_label.toLowerCase().includes(q) ||
          matchesSessionName(meta, s, textFilter);
        if (!localMatch) return false;
      }
      return true;
    });
  }, [sessions, filter, providerFilter, dateRange, textFilter, now, meta, tagFilter, activity]);

  const sorted = useMemo(() => {
    const items = [...filtered];
    items.sort((a, b) => {
      let cmp = 0;
      switch (sortField) {
        case "updated":
          // Order by last conversation turn (what the row shows), not file mtime.
          cmp =
            sessionUpdatedAt(a, activity.get(a.id)?.at) -
            sessionUpdatedAt(b, activity.get(b.id)?.at);
          break;
        case "project":
          cmp = a.project_label.localeCompare(b.project_label);
          break;
        case "title":
          // Sort by the name the row shows: local alias if set, else claude's.
          cmp = sessionTitle(meta, a.id, a.title).localeCompare(
            sessionTitle(meta, b.id, b.title),
          );
          break;
        case "tokens":
          cmp = a.total_tokens - b.total_tokens;
          break;
      }
      return sortDir === "desc" ? -cmp : cmp;
    });
    return items;
  }, [filtered, sortField, sortDir, meta, activity]);

  // ⇧-click ranges follow the list as shown; a filter that hides a picked row drops it from the selection.
  const sortedIds = useMemo(() => sorted.map((s) => s.id), [sorted]);

  const toggleSort = (field: SortField) => {
    if (sortField === field) {
      setSortDir((d) => (d === "desc" ? "asc" : "desc"));
    } else {
      setSortField(field);
      setSortDir("desc");
    }
  };

  return {
    textFilter,
    setTextFilter,
    filter,
    setFilter,
    dateRange,
    setDateRange,
    providerFilter,
    setProviderFilter,
    tagFilter,
    setTagFilter,
    sortField,
    sortDir,
    toggleSort,
    projectMenuGroups,
    selectedCwd,
    sorted,
    sortedIds,
  };
}
