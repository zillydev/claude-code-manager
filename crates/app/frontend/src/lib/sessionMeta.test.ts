import { describe, it, expect } from "vitest";
import {
  DEFAULT_META,
  TAG_PALETTE,
  tagColor,
  entryTags,
  matchesTagFilter,
  pruneTagFilter,
  setAliasIn,
  setNoteIn,
  setSessionTagsIn,
  migrateSessionIn,
  dropSessionIn,
  upsertTagIn,
  removeTagIn,
  addSessionTagIn,
  renameTagIn,
  toggleBookmarkIn,
  bookmarkToggles,
  setTagArchivedIn,
  activeTags,
  archivedTags,
  reconcileMeta,
  nextPaletteColor,
  sessionAlias,
  sessionTitle,
  forkLabel,
  matchesSessionName,
  sessionLines,
  tagSuggestions,
  type SessionMeta,
} from "./sessionMeta";

const base: SessionMeta = {
  version: 1,
  tags: [{ name: "wip", color: "#e5534b" }],
  sessions: { abc: { alias: "auth", tags: ["wip"], note: "n" } },
};

describe("sessionAlias", () => {
  it("is the trimmed alias", () => {
    const m: SessionMeta = { ...base, sessions: { abc: { alias: "  auth  " } } };
    expect(sessionAlias(m, "abc")).toBe("auth");
  });
  it("is null for no entry, no alias or a whitespace alias", () => {
    expect(sessionAlias(base, "nope")).toBeNull();
    expect(sessionAlias({ ...base, sessions: { abc: { note: "n" } } }, "abc")).toBeNull();
    expect(sessionAlias({ ...base, sessions: { abc: { alias: " \t " } } }, "abc")).toBeNull();
  });
});

describe("forkLabel", () => {
  const fork = { id: "abc", fork_label: "why does the test hang?" };
  it("uses the alias when one is set", () => {
    expect(forkLabel(base, fork)).toBe("auth");
  });
  it("falls through a blank alias", () => {
    const m: SessionMeta = { ...base, sessions: { abc: { alias: "  " } } };
    expect(forkLabel(m, fork)).toBe("why does the test hang?");
  });
  it("uses the fork label when there is no alias", () => {
    expect(forkLabel(DEFAULT_META, fork)).toBe("why does the test hang?");
  });
  it("names a fork with neither", () => {
    expect(forkLabel(DEFAULT_META, { id: "abc", fork_label: null })).toBe("(no prompt yet)");
  });
});

describe("sessionTitle", () => {
  it("uses the alias when one is set (what the row shows)", () => {
    expect(sessionTitle(base, "abc", "claude auto name")).toBe("auth");
  });
  it("falls back to claude's title when there is no entry", () => {
    expect(sessionTitle(base, "unknown", "claude auto name")).toBe(
      "claude auto name",
    );
  });
  it("falls back when the entry has no alias", () => {
    const m: SessionMeta = { ...base, sessions: { abc: { tags: ["wip"] } } };
    expect(sessionTitle(m, "abc", "claude auto name")).toBe("claude auto name");
  });
  it("treats a blank/whitespace alias as unset", () => {
    const m: SessionMeta = { ...base, sessions: { abc: { alias: "   " } } };
    expect(sessionTitle(m, "abc", "claude auto name")).toBe("claude auto name");
  });
});

describe("tagSuggestions", () => {
  const many: SessionMeta = {
    version: 1,
    tags: Array.from({ length: 12 }, (_, i) => ({
      name: `tag-${i}`,
      color: TAG_PALETTE[i % TAG_PALETTE.length],
    })),
    sessions: {},
  };

  it("returns EVERY match, with no cap", () => {
    // Regression: a fixed .slice(0, 8) hid the tail of the registry once it grew
    // past 8, so tags existed in the filter but were unreachable in the editor.
    expect(tagSuggestions(many, [], "")).toHaveLength(12);
  });
  it("excludes tags the session already has", () => {
    const s = tagSuggestions(many, ["tag-0", "tag-1"], "");
    expect(s).toHaveLength(10);
    expect(s.map((t) => t.name)).not.toContain("tag-0");
  });
  it("narrows by a case-insensitive query", () => {
    expect(tagSuggestions(base, [], "WI").map((t) => t.name)).toEqual(["wip"]);
    expect(tagSuggestions(base, [], "zzz")).toEqual([]);
  });
});

describe("matchesSessionName", () => {
  // base: sessions.abc has alias "auth".
  const row = (id: string, title: string, latest_prompt: string | null = null) => ({ id, title, latest_prompt });
  it("matches the local alias", () => {
    expect(matchesSessionName(base, row("abc", "claude auto name"), "AUT")).toBe(true);
  });
  it("still matches the title an alias hides", () => {
    expect(matchesSessionName(base, row("abc", "refactor login"), "refactor")).toBe(true);
  });
  it("matches the title when there is no alias", () => {
    expect(matchesSessionName(base, row("nope", "refactor login"), "login")).toBe(true);
  });
  it("matches the latest prompt shown under the name", () => {
    expect(matchesSessionName(base, row("nope", "Login refactor", "now fix the tests"), "fix the")).toBe(true);
  });
  it("does not match an unrelated query", () => {
    expect(matchesSessionName(base, row("abc", "refactor login", "and more"), "zzz")).toBe(false);
  });
  it("does not match across the boundary between names", () => {
    expect(matchesSessionName(base, row("abc", "refactor"), "authrefactor")).toBe(false);
    expect(matchesSessionName(base, row("nope", "refactor", "go"), "refactorgo")).toBe(false);
  });
  it("an empty query matches everything", () => {
    expect(matchesSessionName(base, row("abc", "anything"), "   ")).toBe(true);
  });
});

describe("sessionLines", () => {
  const row = (id: string, title: string, latest_prompt: string | null) => ({ id, title, latest_prompt });
  it("names the session and keeps its latest prompt beneath unless that is the name", () => {
    expect(sessionLines(base, row("nope", "Login refactor", "now fix the tests"))).toEqual({ name: "Login refactor", prompt: "now fix the tests" });
    expect(sessionLines(base, row("nope", "fix the tests", "fix the tests"))).toEqual({ name: "fix the tests", prompt: null });
    expect(sessionLines(base, row("nope", "Login refactor", null))).toEqual({ name: "Login refactor", prompt: null });
  });
  it("names an aliased session by its alias", () => {
    expect(sessionLines(base, row("abc", "fix the tests", "fix the tests"))).toEqual({ name: "auth", prompt: "fix the tests" });
  });
});

describe("tagColor", () => {
  it("resolves a registered tag's color", () => {
    expect(tagColor(base, "wip")).toBe("#e5534b");
  });
  it("falls back to neutral for an unknown tag", () => {
    expect(tagColor(base, "ghost")).toBe("#8b949e");
  });
});

describe("setAliasIn", () => {
  it("sets a trimmed alias", () => {
    const m = setAliasIn(DEFAULT_META, "x", "  hello  ");
    expect(m.sessions["x"].alias).toBe("hello");
  });
  it("clearing the alias prunes an otherwise-empty entry", () => {
    const m = setAliasIn(DEFAULT_META, "x", "hi");
    const m2 = setAliasIn(m, "x", "");
    expect(m2.sessions["x"]).toBeUndefined();
  });
  it("clearing the alias keeps an entry that still has tags", () => {
    const m = setSessionTagsIn(setAliasIn(DEFAULT_META, "x", "hi"), "x", ["wip"]);
    const m2 = setAliasIn(m, "x", null);
    expect(m2.sessions["x"]).toEqual({ tags: ["wip"] });
  });
  it("does not mutate the input", () => {
    const m = setAliasIn(base, "abc", "new");
    expect(base.sessions["abc"].alias).toBe("auth");
    expect(m.sessions["abc"].alias).toBe("new");
  });
});

describe("setNoteIn", () => {
  it("sets and clears a note (empty prunes when nothing else)", () => {
    const m = setNoteIn(DEFAULT_META, "x", "remember this");
    expect(m.sessions["x"].note).toBe("remember this");
    expect(setNoteIn(m, "x", "").sessions["x"]).toBeUndefined();
  });
});

describe("setSessionTagsIn", () => {
  it("sets tags and empty list prunes", () => {
    const m = setSessionTagsIn(DEFAULT_META, "x", ["a", "b"]);
    expect(entryTags(m.sessions["x"])).toEqual(["a", "b"]);
    expect(setSessionTagsIn(m, "x", []).sessions["x"]).toBeUndefined();
  });
});

describe("upsertTagIn", () => {
  it("creates a new tag", () => {
    const m = upsertTagIn(DEFAULT_META, "api", "#539bf5");
    expect(m.tags).toEqual([{ name: "api", color: "#539bf5" }]);
  });
  it("recolors an existing tag without duplicating", () => {
    const m = upsertTagIn(base, "wip", "#57ab5a");
    expect(m.tags).toEqual([{ name: "wip", color: "#57ab5a" }]);
  });
});

describe("removeTagIn", () => {
  it("removes from the registry AND from every session, pruning empties", () => {
    const m = removeTagIn(base, "wip");
    expect(m.tags).toEqual([]);
    // abc still has alias + note, so it survives without the tag.
    expect(m.sessions["abc"]).toEqual({ alias: "auth", note: "n" });
    const only: SessionMeta = {
      version: 1,
      tags: [{ name: "wip", color: "#e5534b" }],
      sessions: { z: { tags: ["wip"] } },
    };
    expect(removeTagIn(only, "wip").sessions["z"]).toBeUndefined();
  });
});

describe("addSessionTagIn", () => {
  it("creates the registry entry AND adds to the session in ONE meta", () => {
    // Regression: doing these as two separate writes raced — one half was lost.
    const m = addSessionTagIn(DEFAULT_META, "x", "wip");
    expect(m.tags).toEqual([{ name: "wip", color: TAG_PALETTE[0] }]);
    expect(entryTags(m.sessions["x"])).toEqual(["wip"]);
  });
  it("reuses an existing registry tag (no duplicate, color kept)", () => {
    const m = addSessionTagIn(base, "x", "wip");
    expect(m.tags).toEqual([{ name: "wip", color: "#e5534b" }]);
    expect(entryTags(m.sessions["x"])).toEqual(["wip"]);
  });
  it("heals a dangling tag: session already has it, registry gets created", () => {
    const dangling: SessionMeta = {
      version: 1,
      tags: [],
      sessions: { z: { tags: ["ghost"] } },
    };
    const m = addSessionTagIn(dangling, "z", "ghost");
    expect(m.tags).toEqual([{ name: "ghost", color: TAG_PALETTE[0] }]);
    expect(entryTags(m.sessions["z"])).toEqual(["ghost"]); // no duplicate
  });
  it("ignores empty names", () => {
    expect(addSessionTagIn(base, "x", "   ")).toEqual(base);
  });
});

describe("renameTagIn", () => {
  it("renames the registry entry (keeping color) and updates sessions", () => {
    const m = renameTagIn(base, "wip", "todo");
    expect(m.tags).toEqual([{ name: "todo", color: "#e5534b" }]);
    expect(m.sessions["abc"]).toEqual({ alias: "auth", tags: ["todo"], note: "n" });
  });
  it("merges into an existing target (drops the old entry, dedups sessions)", () => {
    const m: SessionMeta = {
      version: 1,
      tags: [
        { name: "a", color: "#e5534b" },
        { name: "b", color: "#f0883e" },
      ],
      sessions: { s1: { tags: ["a"] }, s2: { tags: ["a", "b"] } },
    };
    const r = renameTagIn(m, "a", "b");
    expect(r.tags).toEqual([{ name: "b", color: "#f0883e" }]);
    expect(entryTags(r.sessions["s1"])).toEqual(["b"]);
    expect(entryTags(r.sessions["s2"])).toEqual(["b"]);
  });
  it("no-ops on empty, unchanged, or unknown name", () => {
    expect(renameTagIn(base, "wip", "  ")).toBe(base);
    expect(renameTagIn(base, "wip", "wip")).toBe(base);
    expect(renameTagIn(base, "ghost", "x")).toBe(base);
  });
});

describe("reconcileMeta", () => {
  it("registers session tags missing from the registry, with palette colors", () => {
    // Legacy data from the old tag-write race: `ghost`/`orphan` sit on sessions
    // but aren't in the registry, so they never appeared in the tag selector.
    const m: SessionMeta = {
      version: 1,
      tags: [{ name: "wip", color: TAG_PALETTE[0] }],
      sessions: { a: { tags: ["wip", "ghost"] }, b: { tags: ["orphan"] } },
    };
    const r = reconcileMeta(m);
    expect(r.tags.map((t) => t.name).sort()).toEqual(["ghost", "orphan", "wip"]);
    expect(r.tags.every((t) => !!t.color)).toBe(true); // every registered tag colored
    expect(r.tags.find((t) => t.name === "wip")!.color).toBe(TAG_PALETTE[0]); // kept
  });
  it("returns the SAME object when nothing is missing (no needless write)", () => {
    const m: SessionMeta = {
      version: 1,
      tags: [{ name: "wip", color: TAG_PALETTE[0] }],
      sessions: { a: { tags: ["wip"] } },
    };
    expect(reconcileMeta(m)).toBe(m);
  });
  it("leaves orphan registry tags (used by no session) alone", () => {
    const m: SessionMeta = {
      version: 1,
      tags: [{ name: "unused", color: TAG_PALETTE[0] }],
      sessions: {},
    };
    expect(reconcileMeta(m)).toBe(m);
  });
});

describe("nextPaletteColor", () => {
  it("picks the first palette color when registry is empty", () => {
    expect(nextPaletteColor(DEFAULT_META)).toBe(TAG_PALETTE[0]);
  });
  it("picks the least-used palette color", () => {
    const m: SessionMeta = {
      version: 1,
      tags: [
        { name: "a", color: TAG_PALETTE[0] },
        { name: "b", color: TAG_PALETTE[1] },
      ],
      sessions: {},
    };
    expect(nextPaletteColor(m)).toBe(TAG_PALETTE[2]);
  });
});

describe("matchesTagFilter", () => {
  it("empty selection matches everything", () => {
    expect(matchesTagFilter(undefined, new Set())).toBe(true);
  });
  it("matches when the entry has ANY selected tag", () => {
    expect(matchesTagFilter({ tags: ["wip", "api"] }, new Set(["api"]))).toBe(true);
    expect(matchesTagFilter({ tags: ["wip"] }, new Set(["api"]))).toBe(false);
    expect(matchesTagFilter(undefined, new Set(["api"]))).toBe(false);
  });
});

describe("pruneTagFilter", () => {
  const tags = [
    { name: "api", color: "#111" },
    { name: "wip", color: "#222" },
  ];

  it("drops a selected tag that was deleted from the registry", () => {
    // The reported bug: delete a selected tag in Manage Tags and it stayed
    // selected, matching nothing — with its row gone there was no way to
    // unselect it.
    const after = removeTagIn(
      { ...DEFAULT_META, tags, sessions: {} },
      "api",
    );
    expect([...pruneTagFilter(new Set(["api", "wip"]), after.tags)]).toEqual(["wip"]);
  });

  it("clears the filter when the last tag is deleted", () => {
    // The unrecoverable case: with no tags left the whole filter dropdown
    // unmounts, taking "Clear filter" with it.
    expect(pruneTagFilter(new Set(["api"]), []).size).toBe(0);
  });

  it("drops the old name after a rename", () => {
    const after = renameTagIn({ ...DEFAULT_META, tags, sessions: {} }, "api", "backend");
    expect([...pruneTagFilter(new Set(["api"]), after.tags)]).toEqual([]);
  });

  it("returns the SAME set when every selection still exists", () => {
    // Identity matters: the effect assigns the result back unconditionally, and
    // React bails out on Object.is, so an unchanged filter must not re-render.
    const sel = new Set(["api"]);
    expect(pruneTagFilter(sel, tags)).toBe(sel);
  });

  it("returns the same empty set when nothing is selected", () => {
    const sel = new Set<string>();
    expect(pruneTagFilter(sel, [])).toBe(sel);
  });
});

describe("toggleBookmarkIn", () => {
  it("adds then removes, pruning an otherwise-empty entry", () => {
    const m = toggleBookmarkIn(DEFAULT_META, "x", "u1");
    expect(m.sessions["x"].bookmarks).toEqual(["u1"]);
    const m2 = toggleBookmarkIn(m, "x", "u1");
    expect(m2.sessions["x"]).toBeUndefined();
  });

  it("keeps insertion order and other bookmarks intact", () => {
    let m = toggleBookmarkIn(DEFAULT_META, "x", "u1");
    m = toggleBookmarkIn(m, "x", "u2");
    m = toggleBookmarkIn(m, "x", "u3");
    m = toggleBookmarkIn(m, "x", "u2");
    expect(m.sessions["x"].bookmarks).toEqual(["u1", "u3"]);
  });

  it("an entry with ONLY bookmarks survives pruning", () => {
    // The prune rule predates bookmarks; forgetting it here would silently drop
    // a bookmark-only entry on the next unrelated meta write.
    const m = toggleBookmarkIn(DEFAULT_META, "x", "u1");
    const m2 = setAliasIn(m, "x", "");
    expect(m2.sessions["x"]).toEqual({ bookmarks: ["u1"] });
  });

  it("does not mutate the input", () => {
    const m = toggleBookmarkIn(base, "abc", "u1");
    expect(base.sessions["abc"].bookmarks).toBeUndefined();
    expect(m.sessions["abc"].bookmarks).toEqual(["u1"]);
  });
});

describe("archived tags", () => {
  const two: SessionMeta = {
    version: 1,
    tags: [{ name: "wip", color: "#111" }, { name: "old", color: "#222" }],
    sessions: { s1: { tags: ["old"] } },
  };

  it("archives and unarchives without touching sessions", () => {
    const m = setTagArchivedIn(two, "old", true);
    expect(m.tags.find((t) => t.name === "old")?.archived).toBe(true);
    expect(m.sessions.s1.tags).toEqual(["old"]); // still applied
    const back = setTagArchivedIn(m, "old", false);
    expect(back.tags.find((t) => t.name === "old")).toEqual({ name: "old", color: "#222" });
  });

  it("choosers read activeTags; archived stays in the registry", () => {
    const m = setTagArchivedIn(two, "old", true);
    expect(activeTags(m).map((t) => t.name)).toEqual(["wip"]);
    expect(archivedTags(m).map((t) => t.name)).toEqual(["old"]);
    expect(m.tags).toHaveLength(2);
  });

  it("tagSuggestions hides archived by default and offers them on request", () => {
    const m = setTagArchivedIn(two, "old", true);
    expect(tagSuggestions(m, [], "").map((t) => t.name)).toEqual(["wip"]);
    expect(tagSuggestions(m, [], "", { includeArchived: true }).map((t) => t.name)).toEqual([
      "wip", "old",
    ]);
  });

  it("an archived tag stays selectable in the filter (only unknown names prune)", () => {
    // Deliberately selected via "show archived": the menu re-lists it so it can
    // always be unselected; pruning it would silently widen the list.
    const m = setTagArchivedIn(two, "old", true);
    const sel = new Set(["wip", "old"]);
    expect(pruneTagFilter(sel, m.tags)).toBe(sel);
  });

  it("rename and recolor keep the archived flag", () => {
    const m = setTagArchivedIn(two, "old", true);
    expect(renameTagIn(m, "old", "older").tags.find((t) => t.name === "older")?.archived).toBe(true);
    expect(upsertTagIn(m, "old", "#333").tags.find((t) => t.name === "old")?.archived).toBe(true);
  });

  it("unknown name is a no-op", () => {
    expect(setTagArchivedIn(two, "nope", true)).toBe(two);
  });
});

describe("bookmarkToggles", () => {
  it("bookmarks an unmarked turn on its head message", () => {
    expect(bookmarkToggles("a", ["a", "b", "c"], [])).toEqual(["a"]);
    expect(bookmarkToggles("a", ["a", "b"], ["z"])).toEqual(["a"]);
  });

  it("clears every bookmark a merged turn holds, never adding one beside them", () => {
    expect(bookmarkToggles("a", ["a", "b", "c"], ["c"])).toEqual(["c"]);
    expect(bookmarkToggles("a", ["a", "b", "c"], ["b", "a", "z"])).toEqual(["a", "b"]);
  });
});

describe("migrateSessionIn", () => {
  const meta = (sessions: SessionMeta["sessions"]): SessionMeta => ({ version: 1, tags: [], sessions });

  it("moves a pending tab's entry to its conversation", () => {
    const m = migrateSessionIn(meta({ "pending:n": { tags: ["wip"] } }), "pending:n", "conv");
    expect(m.sessions).toEqual({ conv: { tags: ["wip"] } });
  });

  it("only adds tags to a conversation that already has an entry", () => {
    const m = migrateSessionIn(
      meta({ "pending:n": { tags: ["wip"], alias: "x" }, conv: { tags: ["old"], alias: "mine", bookmarks: ["b"] } }),
      "pending:n",
      "conv",
    );
    expect(m.sessions).toEqual({ conv: { tags: ["old", "wip"], alias: "mine", bookmarks: ["b"] } });
  });

  it("drops an entry and leaves meta alone when there is none", () => {
    const base = meta({ "pending:n": { tags: ["wip"] } });
    expect(dropSessionIn(base, "pending:n").sessions).toEqual({});
    expect(migrateSessionIn(base, "pending:other", "conv")).toBe(base);
  });
});
