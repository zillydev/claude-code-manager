import { describe, it, expect } from "vitest";
import fc from "fast-check";
import { createMetaSync, type Stored } from "./metaSync";
import { DEFAULT_META, setAliasIn, type SessionMeta } from "./sessionMeta";

type Step =
  | { kind: "edit"; w: number; id: string; alias: string; fails: boolean }
  | { kind: "reply" | "hear"; w: number };

const WINDOWS = 3;
const step: fc.Arbitrary<Step> = fc.oneof(
  { weight: 3, arbitrary: fc.record({ kind: fc.constant("edit" as const), w: fc.nat(WINDOWS - 1), id: fc.constantFrom("a", "b"), alias: fc.constantFrom("x", "y", "z"), fails: fc.boolean() }) },
  { weight: 1, arbitrary: fc.record({ kind: fc.constant("reply" as const), w: fc.nat(WINDOWS - 1) }) },
  { weight: 2, arbitrary: fc.record({ kind: fc.constant("hear" as const), w: fc.nat(WINDOWS - 1) }) },
);

/** A window as the hook runs one, with the replies and broadcasts on their way to it. */
function window() {
  const w = {
    view: DEFAULT_META,
    replies: [] as (Stored | null)[],
    heard: [] as Stored[],
    sync: createMetaSync((m) => (w.view = m)),
  };
  w.sync.heard({ rev: 0, meta: DEFAULT_META });
  return w;
}

describe("metaSync (properties)", () => {
  it("keeps a window's unanswered edits shown and settles every window on the newest stored revision", () => {
    fc.assert(
      fc.property(fc.array(step, { maxLength: 40 }), (steps) => {
        // The backend: a field-wise merge, as set_session_meta stores an edit; a failed save stores nothing.
        let stored: Stored = { rev: 0, meta: DEFAULT_META };
        const windows = Array.from({ length: WINDOWS }, window);
        const unanswered = new Array<number>(WINDOWS).fill(0);
        for (const s of steps) {
          const win = windows[s.w];
          const before = win.view;
          if (s.kind === "edit") {
            win.view = setAliasIn(win.view, s.id, s.alias);
            win.sync.sending();
            unanswered[s.w]++;
            if (s.fails) {
              win.replies.push(null);
              continue;
            }
            const meta = setAliasIn(stored.meta, s.id, s.alias);
            // An edit that changes nothing stored is not written: its reply carries the same revision, unbroadcast.
            if (JSON.stringify(meta) === JSON.stringify(stored.meta)) {
              win.replies.push({ rev: stored.rev, meta });
              continue;
            }
            stored = { rev: stored.rev + 1, meta };
            win.replies.push(stored);
            windows.forEach((o) => o.heard.push(stored));
          } else if (s.kind === "reply") {
            const r = win.replies.shift();
            if (r === undefined) continue;
            unanswered[s.w]--;
            win.sync.answered(r);
            if (unanswered[s.w] > 0) expect(win.view, "a reply replaced an unanswered edit").toBe(before);
          } else {
            const h = win.heard.shift();
            if (!h) continue;
            win.sync.heard(h);
            if (unanswered[s.w] > 0) expect(win.view, "a broadcast replaced an unanswered edit").toBe(before);
          }
        }
        windows.forEach((win, i) => {
          while (win.replies.length || win.heard.length) {
            const r = win.replies.shift();
            if (r !== undefined) win.sync.answered(r);
            const h = win.heard.shift();
            if (h) win.sync.heard(h);
          }
          expect(win.view, `window ${i}`).toEqual(stored.meta);
        });
      }),
      { numRuns: 500 },
    );
  });

  it("shows the store again once a failed save is the last to answer", () => {
    const shown: SessionMeta[] = [];
    const sync = createMetaSync((m) => shown.push(m));
    const stored = { rev: 3, meta: setAliasIn(DEFAULT_META, "a", "kept") };
    sync.heard(stored);
    sync.sending();
    sync.answered(null);
    expect(shown).toEqual([stored.meta, stored.meta]);
  });

  it("shows the store again when a failed save is followed by one that changes nothing", () => {
    const shown: SessionMeta[] = [];
    const sync = createMetaSync((m) => shown.push(m));
    const stored = { rev: 3, meta: setAliasIn(DEFAULT_META, "a", "kept") };
    sync.heard(stored);
    sync.sending(); // fails: the disk is full
    sync.sending(); // drops a session that was never stored
    sync.answered(null);
    sync.answered({ rev: 3, meta: stored.meta });
    expect(shown, "the failed edit stayed on screen").toEqual([stored.meta, stored.meta]);
  });
});
