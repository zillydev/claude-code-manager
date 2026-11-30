import { describe, it, expect } from "vitest";
import fc from "fast-check";
import {
  DEFAULT_META,
  addSessionTagIn,
  dropSessionIn,
  migrateSessionIn,
  removeTagIn,
  renameTagIn,
  sessionAlias,
  setAliasIn,
  setNoteIn,
  setSessionTagsIn,
  toggleBookmarkIn,
  upsertTagIn,
  type SessionMeta,
} from "./sessionMeta";

const IDS = ["a", "b", "pending:p"] as const;
const text = fc.option(fc.constantFrom("", " ", "\t\n", "x", " y ", "x y"), { nil: null });
const name = fc.constantFrom("wip", "bug", " wip ", "", "done");
const id = fc.constantFrom(...IDS);

type Op =
  | { op: "alias" | "note"; id: string; v: string | null }
  | { op: "tags"; id: string; names: string[] }
  | { op: "bookmark"; id: string; uuid: string }
  | { op: "addTag"; id: string; name: string }
  | { op: "upsert" | "remove"; name: string }
  | { op: "rename"; from: string; to: string }
  | { op: "migrate"; to: string }
  | { op: "drop"; id: string };

const op: fc.Arbitrary<Op> = fc.oneof(
  fc.record({ op: fc.constantFrom("alias" as const, "note" as const), id, v: text }),
  fc.record({ op: fc.constant("tags" as const), id, names: fc.uniqueArray(fc.constantFrom("wip", "bug", "done"), { maxLength: 3 }) }),
  fc.record({ op: fc.constant("bookmark" as const), id, uuid: fc.constantFrom("u1", "u2") }),
  fc.record({ op: fc.constant("addTag" as const), id, name }),
  fc.record({ op: fc.constantFrom("upsert" as const, "remove" as const), name: fc.constantFrom("wip", "bug", "done") }),
  fc.record({ op: fc.constant("rename" as const), from: fc.constantFrom("wip", "bug", "done"), to: name }),
  fc.record({ op: fc.constant("migrate" as const), to: fc.constantFrom("a", "b") }),
  fc.record({ op: fc.constant("drop" as const), id }),
);

function applied(meta: SessionMeta, o: Op): SessionMeta {
  switch (o.op) {
    case "alias": return setAliasIn(meta, o.id, o.v);
    case "note": return setNoteIn(meta, o.id, o.v);
    case "tags": return setSessionTagsIn(meta, o.id, o.names);
    case "bookmark": return toggleBookmarkIn(meta, o.id, o.uuid);
    case "addTag": return addSessionTagIn(meta, o.id, o.name);
    case "upsert": return upsertTagIn(meta, o.name, "#123456");
    case "remove": return removeTagIn(meta, o.name);
    case "rename": return renameTagIn(meta, o.from, o.to);
    case "migrate": return migrateSessionIn(meta, "pending:p", o.to);
    case "drop": return dropSessionIn(meta, o.id);
  }
}

/** What each session should hold, kept the plainest way: whatever was set last, trimmed, with no pruning. */
interface ModelEntry { alias: string | null; note: string | null; tags: string[]; bookmarks: string[] }
type Model = { sessions: Map<string, ModelEntry>; registry: string[] };

const blank = (): ModelEntry => ({ alias: null, note: null, tags: [], bookmarks: [] });

function modelled(m: Model, o: Op): Model {
  const sessions = new Map([...m.sessions].map(([k, e]) => [k, { ...e, tags: [...e.tags], bookmarks: [...e.bookmarks] }]));
  let registry = [...m.registry];
  const at = (k: string) => sessions.get(k) ?? (sessions.set(k, blank()), sessions.get(k)!);
  switch (o.op) {
    case "alias": at(o.id).alias = o.v?.trim() || null; break;
    case "note": at(o.id).note = o.v?.trim() || null; break;
    case "tags": at(o.id).tags = [...o.names]; break;
    case "bookmark": {
      const e = at(o.id);
      e.bookmarks = e.bookmarks.includes(o.uuid) ? e.bookmarks.filter((u) => u !== o.uuid) : [...e.bookmarks, o.uuid];
      break;
    }
    case "addTag": {
      const n = o.name.trim();
      if (!n) break;
      if (!registry.includes(n)) registry.push(n);
      if (!at(o.id).tags.includes(n)) at(o.id).tags.push(n);
      break;
    }
    case "upsert": if (!registry.includes(o.name)) registry.push(o.name); break;
    case "remove":
      registry = registry.filter((r) => r !== o.name);
      sessions.forEach((e) => (e.tags = e.tags.filter((t) => t !== o.name)));
      break;
    case "rename": {
      const to = o.to.trim();
      if (!to || to === o.from || !registry.includes(o.from)) break;
      registry = registry.includes(to) ? registry.filter((r) => r !== o.from) : registry.map((r) => (r === o.from ? to : r));
      sessions.forEach((e) => (e.tags = [...new Set(e.tags.map((t) => (t === o.from ? to : t)))]));
      break;
    }
    case "migrate": {
      const from = sessions.get("pending:p");
      if (!from || isEmpty(from)) break;
      sessions.delete("pending:p");
      const into = sessions.get(o.to);
      if (into && !isEmpty(into)) into.tags = [...new Set([...into.tags, ...from.tags])];
      else sessions.set(o.to, from);
      break;
    }
    case "drop": sessions.delete(o.id); break;
  }
  return { sessions, registry };
}

const isEmpty = (e: ModelEntry) => !e.alias && !e.note && e.tags.length === 0 && e.bookmarks.length === 0;

describe("sessionMeta mutators (properties)", () => {
  it("hold what the model holds, never keep an empty entry, and read a blank alias as none", () => {
    fc.assert(
      fc.property(fc.array(op, { maxLength: 30 }), (ops) => {
        let meta = DEFAULT_META;
        let model: Model = { sessions: new Map(), registry: [] };
        for (const o of ops) {
          meta = applied(meta, o);
          model = modelled(model, o);
          for (const [k, e] of Object.entries(meta.sessions)) {
            expect(!e.alias && !e.note && !e.tags?.length && !e.bookmarks?.length, `empty entry ${k} kept`).toBe(false);
            if (e.alias != null) expect(e.alias.trim(), "a stored alias is trimmed").toBe(e.alias);
          }
          for (const k of IDS) {
            const want = model.sessions.get(k) ?? blank();
            const got = meta.sessions[k];
            expect(k in meta.sessions, `entry ${k} present`).toBe(!isEmpty(want));
            expect(sessionAlias(meta, k)).toBe(want.alias);
            expect(got?.note ?? null).toBe(want.note);
            expect(got?.tags ?? []).toEqual(want.tags);
            expect(got?.bookmarks ?? []).toEqual(want.bookmarks);
          }
          expect(meta.tags.map((t) => t.name)).toEqual(model.registry);
        }
      }),
      { numRuns: 400 },
    );
  });

  it("read a whitespace-only alias as none whichever way it was set", () => {
    fc.assert(
      fc.property(fc.stringMatching(/^[ \t\n]*$/), id, (ws, k) => {
        const named = setAliasIn(DEFAULT_META, k, "kept");
        for (const meta of [setAliasIn(DEFAULT_META, k, ws), setAliasIn(named, k, ws)]) {
          expect(sessionAlias(meta, k)).toBeNull();
          expect(k in meta.sessions).toBe(false);
        }
        const raw: SessionMeta = { ...DEFAULT_META, sessions: { [k]: { alias: ws } } };
        expect(sessionAlias(raw, k), "a blank alias from another writer").toBeNull();
      }),
    );
  });
});
