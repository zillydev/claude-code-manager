import type { SessionSummary } from "../types";

/** A project as the sidebar's filter menu sees it: a name plus every distinct
 *  cwd sessions under that name were run in (>1 = a collision that expands to
 *  per-directory entries). */
export interface ProjectGroup {
  name: string;
  cwds: string[];
}

/** Case-insensitive substring match, with whitespace trimmed. An empty query
 *  matches everything — the menus show their full list until you type. */
export function matches(haystack: string, query: string): boolean {
  const q = query.trim().toLowerCase();
  if (!q) return true;
  return haystack.toLowerCase().includes(q);
}

/**
 * Filter project groups by `query`. A plain word matches the project NAME only
 * (keeping all its cwds), so `lab` doesn't also find every project under
 * `…/lab/…`. A query containing `/` is a path search instead, narrowing each
 * group to the cwds that contain it — how `work/mono` picks one of two `mono`s.
 */
export function matchProjectGroups(groups: ProjectGroup[], query: string): ProjectGroup[] {
  if (!query.trim()) return groups;
  if (!query.includes("/")) return groups.filter((g) => matches(g.name, query));
  const out: ProjectGroup[] = [];
  for (const g of groups) {
    const cwds = g.cwds.filter((c) => matches(c, query));
    if (cwds.length > 0) out.push({ name: g.name, cwds });
  }
  return out;
}

/** Group sessions by project name (basename), each with its distinct cwds.
 *  A group with >1 cwd is a "collision" and expands to per-directory options. */
export function projectGroups(sessions: SessionSummary[]): ProjectGroup[] {
  const byName = new Map<string, Set<string>>();
  for (const s of sessions) {
    const set = byName.get(s.project_label) ?? new Set<string>();
    if (s.cwd) set.add(s.cwd);
    byName.set(s.project_label, set);
  }
  return [...byName.entries()]
    .map(([name, cwds]) => ({ name, cwds: [...cwds].sort() }))
    .sort((a, b) => a.name.localeCompare(b.name));
}

/** The project menu's groups while the list is narrowed to one provider: that provider's projects, plus the one the
 *  project filter already names (from `all`), so narrowing never strands a selection outside its own menu. */
export function menuGroups(all: ProjectGroup[], narrowed: ProjectGroup[], selected: string): ProjectGroup[] {
  if (!selected || projectExists(selected, narrowed)) return narrowed;
  const name = selected.startsWith("name:") ? selected.slice(5) : null;
  const cwd = selected.startsWith("dir:") ? selected.slice(4) : null;
  const from = all.find((g) => (name !== null ? g.name === name : cwd !== null && g.cwds.includes(cwd)));
  if (!from) return narrowed;
  const kept = cwd !== null ? [cwd] : from.cwds;
  const merged = new Map(narrowed.map((g) => [g.name, g.cwds]));
  merged.set(from.name, [...new Set([...(merged.get(from.name) ?? []), ...kept])].sort());
  return [...merged.entries()].map(([n, cwds]) => ({ name: n, cwds })).sort((a, b) => a.name.localeCompare(b.name));
}

/** Whether a sidebar filter value ("" | `name:x` | `dir:/p`) still resolves —
 *  a remembered default project whose sessions are gone must not silently
 *  filter the list down to nothing. "" (all projects) always resolves. */
export function projectExists(value: string, groups: ProjectGroup[]): boolean {
  if (!value) return true;
  if (value.startsWith("dir:")) {
    const cwd = value.slice(4);
    return groups.some((g) => g.cwds.includes(cwd));
  }
  if (value.startsWith("name:")) {
    const name = value.slice(5);
    return groups.some((g) => g.name === name);
  }
  return false;
}
