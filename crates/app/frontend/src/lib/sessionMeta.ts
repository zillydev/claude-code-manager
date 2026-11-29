// Claude-manager-local session organization: global colored tags + per-session
// alias/tags/note. Mirrors the Rust `session_meta` store; every mutator is pure
// (returns a new SessionMeta) and prunes entries with no remaining fields.

import type { SessionSummary } from "../types";

export interface Tag {
  name: string;
  color: string;
  /** Retired from choosers (filter menu, editor suggestions, find autocomplete)
   *  but still applied wherever it was. Mirrors the Rust Tag struct. */
  archived?: boolean;
}

export interface SessionEntry {
  alias?: string | null;
  tags?: string[];
  note?: string | null;
  /** Bookmarked message uuids (the turn's HEAD uuid), insertion order. */
  bookmarks?: string[];
}

export interface SessionMeta {
  version: number;
  tags: Tag[];
  sessions: Record<string, SessionEntry>;
}

export const DEFAULT_META: SessionMeta = { version: 1, tags: [], sessions: {} };

/** GitHub-label-ish colors that read on both themes (chips carry explicit color). */
export const TAG_PALETTE = [
  "#e5534b", // red
  "#f0883e", // orange
  "#d4a72c", // yellow
  "#57ab5a", // green
  "#39c5cf", // cyan
  "#539bf5", // blue
  "#986ee2", // purple
  "#e275ad", // pink
];

const FALLBACK_COLOR = "#8b949e"; // a tag name missing from the registry self-heals

export function tagColor(meta: SessionMeta, name: string): string {
  return meta.tags.find((t) => t.name === name)?.color ?? FALLBACK_COLOR;
}

export function entryTags(entry: SessionEntry | undefined): string[] {
  return entry?.tags ?? [];
}

/** A session's local alias, or null when it has none; a blank/whitespace alias counts as none. */
export function sessionAlias(meta: SessionMeta, id: string): string | null {
  return meta.sessions[id]?.alias?.trim() || null;
}

/**
 * The name the sidebar shows for a session: its local alias if set, else
 * claude's auto-generated title. Sorting and text-filtering by "title" must use
 * this so a renamed session orders and matches by what the user actually sees.
 * A blank/whitespace alias falls back to claude's title.
 */
export function sessionTitle(
  meta: SessionMeta,
  id: string,
  claudeTitle: string,
): string {
  return sessionAlias(meta, id) || claudeTitle;
}

/** What a fork is listed as under its parent: its alias, else what it was made to ask. */
export function forkLabel(
  meta: SessionMeta,
  session: Pick<SessionSummary, "id" | "fork_label">,
): string {
  return sessionAlias(meta, session.id) || session.fork_label || "(no prompt yet)";
}

/** What a session is shown as: its name (see `sessionTitle`), and beneath it its latest prompt unless that is the name. */
export function sessionLines(
  meta: SessionMeta,
  session: Pick<SessionSummary, "id" | "title" | "latest_prompt">,
): { name: string; prompt: string | null } {
  const name = sessionTitle(meta, session.id, session.title);
  return { name, prompt: session.latest_prompt && session.latest_prompt !== name ? session.latest_prompt : null };
}

/** Whether `query` matches the session's alias, its latest prompt, or the title an alias hides; an empty one matches all. */
export function matchesSessionName(
  meta: SessionMeta,
  session: Pick<SessionSummary, "id" | "title" | "latest_prompt">,
  query: string,
): boolean {
  const q = query.trim().toLowerCase();
  if (!q) return true;
  // "\n" joins the names so a query can't match across their boundary.
  return [sessionAlias(meta, session.id), session.title, session.latest_prompt].filter(Boolean).join("\n").toLowerCase().includes(q);
}

/** Sidebar tag filter: empty selection matches all; else ANY-of semantics. */
/**
 * Drop selected tag names that no longer exist in the registry.
 *
 * The sidebar's tag filter holds names, but the registry can change underneath
 * it — a tag deleted or renamed in Manage Tags, in this window or another one.
 * A leftover name matches no session, so the list silently empties; and once the
 * registry is empty the whole filter dropdown unmounts, taking "Clear filter"
 * with it and leaving no way back. Reconciling against the registry is what
 * keeps the filter's domain and the registry from drifting apart.
 *
 * Returns the SAME Set when nothing changed, so callers can assign it back
 * unconditionally without causing a re-render.
 */
export function pruneTagFilter(selected: Set<string>, tags: Tag[]): Set<string> {
  // Archived tags are NOT pruned: a selection made via "show archived" is
  // deliberate, and the menu re-lists any selected archived tag so it can
  // always be unselected. Only names the registry no longer knows are ghosts.
  const known = new Set(tags.map((t) => t.name));
  let dropped = false;
  for (const name of selected) {
    if (!known.has(name)) {
      dropped = true;
      break;
    }
  }
  if (!dropped) return selected;
  return new Set([...selected].filter((name) => known.has(name)));
}

export function matchesTagFilter(
  entry: SessionEntry | undefined,
  selected: Set<string>,
): boolean {
  if (selected.size === 0) return true;
  return entryTags(entry).some((t) => selected.has(t));
}

/**
 * Registry tags offerable for a session: those it doesn't already carry,
 * narrowed by `query` (case-insensitive substring; empty = all).
 *
 * Deliberately NOT capped. A fixed cap silently hid tags once the registry grew
 * past it — the editor is where you pick an existing tag, so every one must stay
 * reachable. Callers scroll the list instead of truncating it.
 */
export function tagSuggestions(
  meta: SessionMeta,
  current: string[],
  query: string,
  opts: { includeArchived?: boolean } = {},
): Tag[] {
  const q = query.trim().toLowerCase();
  return meta.tags
    .filter((t) => opts.includeArchived || !t.archived)
    .filter((t) => !current.includes(t.name))
    .filter((t) => !q || t.name.toLowerCase().includes(q));
}

/** Registry tags that choosers should offer by default — the ONE derivation
 *  every filter menu / suggestion list / autocomplete reads, so archived tags
 *  disappear from all of them together. Archived tags stay in `meta.tags`
 *  (and on every session carrying them); "show archived" surfaces read the
 *  full registry instead. */
export function activeTags(meta: SessionMeta): Tag[] {
  return meta.tags.filter((t) => !t.archived);
}

export function archivedTags(meta: SessionMeta): Tag[] {
  return meta.tags.filter((t) => t.archived);
}

/** Archive/unarchive a registry tag. Sessions are untouched — the tag stays
 *  applied; it just leaves the choosers. Unknown names are a no-op. */
export function setTagArchivedIn(meta: SessionMeta, name: string, archived: boolean): SessionMeta {
  if (!meta.tags.some((t) => t.name === name)) return meta;
  return {
    ...meta,
    tags: meta.tags.map((t) => {
      if (t.name !== name) return t;
      const next: Tag = { name: t.name, color: t.color };
      if (archived) next.archived = true;
      return next;
    }),
  };
}

/** Least-used palette color, so new tags spread across the palette. */
export function nextPaletteColor(meta: SessionMeta): string {
  const counts = new Map(TAG_PALETTE.map((c) => [c, 0]));
  for (const t of meta.tags) counts.set(t.color, (counts.get(t.color) ?? 0) + 1);
  let best = TAG_PALETTE[0];
  for (const c of TAG_PALETTE) {
    if ((counts.get(c) ?? 0) < (counts.get(best) ?? 0)) best = c;
  }
  return best;
}

function withEntry(
  meta: SessionMeta,
  id: string,
  patch: (e: SessionEntry) => SessionEntry,
): SessionMeta {
  const cur = meta.sessions[id] ?? {};
  const next = patch({ ...cur });
  const sessions = { ...meta.sessions };
  // Prune: an entry with no alias, tags, note, or bookmarks is dropped entirely.
  if (
    !next.alias &&
    !next.note &&
    (next.tags?.length ?? 0) === 0 &&
    (next.bookmarks?.length ?? 0) === 0
  ) {
    delete sessions[id];
  } else {
    // Normalize away empty fields so the stored JSON stays minimal.
    const clean: SessionEntry = {};
    if (next.alias) clean.alias = next.alias;
    if (next.tags && next.tags.length > 0) clean.tags = next.tags;
    if (next.note) clean.note = next.note;
    if (next.bookmarks && next.bookmarks.length > 0) clean.bookmarks = next.bookmarks;
    sessions[id] = clean;
  }
  return { ...meta, sessions };
}

export function setAliasIn(meta: SessionMeta, id: string, alias: string | null): SessionMeta {
  const v = alias?.trim() || null;
  return withEntry(meta, id, (e) => ({ ...e, alias: v }));
}

export function setNoteIn(meta: SessionMeta, id: string, note: string | null): SessionMeta {
  const v = note?.trim() || null;
  return withEntry(meta, id, (e) => ({ ...e, note: v }));
}

/** Move what a pending tab was given to the conversation it bound to. A conversation that already has an
 *  entry (a pending tab that resumed it) keeps its own alias, note and bookmarks and gains the tags. */
export function migrateSessionIn(meta: SessionMeta, oldId: string, newId: string): SessionMeta {
  const from = meta.sessions[oldId];
  if (!from) return meta;
  const sessions = { ...meta.sessions };
  delete sessions[oldId];
  const into = sessions[newId];
  sessions[newId] = into ? { ...into, tags: [...new Set([...(into.tags ?? []), ...(from.tags ?? [])])] } : from;
  return { ...meta, sessions };
}

/** Forget a session's entry: a pending tab that closed before it had a conversation, or a session deleted for good. */
export function dropSessionIn(meta: SessionMeta, id: string): SessionMeta {
  if (!(id in meta.sessions)) return meta;
  const sessions = { ...meta.sessions };
  delete sessions[id];
  return { ...meta, sessions };
}

export function setSessionTagsIn(meta: SessionMeta, id: string, names: string[]): SessionMeta {
  return withEntry(meta, id, (e) => ({ ...e, tags: names }));
}

/** Toggle a message bookmark on a session. The uuid is the turn's HEAD uuid —
 *  stable across renders and present in the turn's `data-msg-uuids`, so every
 *  view (marker, jump list, global browser) resolves it the same way. */
export function toggleBookmarkIn(meta: SessionMeta, id: string, uuid: string): SessionMeta {
  return withEntry(meta, id, (e) => {
    const cur = e.bookmarks ?? [];
    return {
      ...e,
      bookmarks: cur.includes(uuid) ? cur.filter((u) => u !== uuid) : [...cur, uuid],
    };
  });
}

/** The bookmarks to toggle when a turn's bookmark is clicked. A turn covering several messages is bookmarked when
 *  any of them is, so clearing it removes each one it holds; an unmarked turn gains one on its head message. */
export function bookmarkToggles(uuid: string, uuids: string[], bookmarks: string[]): string[] {
  const held = [...new Set([uuid, ...uuids])].filter((u) => bookmarks.includes(u));
  return held.length > 0 ? held : [uuid];
}

/** Create a tag, or recolor it if the name already exists. */
export function upsertTagIn(meta: SessionMeta, name: string, color: string): SessionMeta {
  const tags = meta.tags.some((t) => t.name === name)
    ? meta.tags.map((t) => (t.name === name ? { ...t, color } : t))
    : [...meta.tags, { name, color }];
  return { ...meta, tags };
}

/** Add a tag to a session ATOMICALLY: ensure the registry entry exists (created
 *  with the next palette color) and add the name to the session, in ONE returned
 *  meta. Doing these as two separate persisted writes raced — whichever write
 *  landed last erased the other half (dangling session tags / orphan registry
 *  entries). Registry-ensure runs even if the session already has the name, so
 *  re-adding a dangling tag self-heals it. */
export function addSessionTagIn(meta: SessionMeta, id: string, name: string): SessionMeta {
  const n = name.trim();
  if (!n) return meta;
  let next = meta;
  if (!next.tags.some((t) => t.name === n)) {
    next = upsertTagIn(next, n, nextPaletteColor(next));
  }
  const cur = entryTags(next.sessions[id]);
  if (cur.includes(n)) return next;
  return setSessionTagsIn(next, id, [...cur, n]);
}

/** Heal a store where sessions reference tags absent from the registry (legacy
 *  data from the old tag-write race — such tags rendered with a fallback color
 *  and never appeared in the tag selector). Adds each missing name to the
 *  registry with a spread palette color. Orphan registry tags (used by no
 *  session) are left alone — an unused tag is valid. Returns the SAME object
 *  when nothing is missing, so callers can skip a needless persist. */
export function reconcileMeta(meta: SessionMeta): SessionMeta {
  const registered = new Set(meta.tags.map((t) => t.name));
  const missing: string[] = [];
  const seen = new Set<string>();
  for (const e of Object.values(meta.sessions)) {
    for (const name of e.tags ?? []) {
      if (!registered.has(name) && !seen.has(name)) {
        seen.add(name);
        missing.push(name);
      }
    }
  }
  if (missing.length === 0) return meta;
  let next = meta;
  for (const name of missing) {
    next = upsertTagIn(next, name, nextPaletteColor(next));
  }
  return next;
}

/** Rename a registry tag and update every session that references it. Renaming
 *  onto an EXISTING tag name merges: the old registry entry is dropped (the
 *  target's color wins) and sessions carrying both are deduped. No-op on an
 *  empty/unchanged/unknown name. */
export function renameTagIn(meta: SessionMeta, oldName: string, newName: string): SessionMeta {
  const nn = newName.trim();
  if (!nn || nn === oldName || !meta.tags.some((t) => t.name === oldName)) return meta;
  const targetExists = meta.tags.some((t) => t.name === nn);
  const tags = targetExists
    ? meta.tags.filter((t) => t.name !== oldName)
    : meta.tags.map((t) => (t.name === oldName ? { ...t, name: nn } : t));
  let next: SessionMeta = { ...meta, tags };
  for (const [id, e] of Object.entries(meta.sessions)) {
    if (e.tags?.includes(oldName)) {
      const replaced = [...new Set((e.tags ?? []).map((t) => (t === oldName ? nn : t)))];
      next = setSessionTagsIn(next, id, replaced);
    }
  }
  return next;
}

/** Delete a tag from the registry and strip it from every session (pruning). */
export function removeTagIn(meta: SessionMeta, name: string): SessionMeta {
  let next: SessionMeta = { ...meta, tags: meta.tags.filter((t) => t.name !== name) };
  for (const [id, e] of Object.entries(next.sessions)) {
    if (e.tags?.includes(name)) {
      next = setSessionTagsIn(
        next,
        id,
        (e.tags ?? []).filter((t) => t !== name),
      );
    }
  }
  return next;
}
