import { describe, it, expect } from "vitest";
import fc from "fast-check";
import { createTranscriptLoader, type LoaderDeps, type LoaderSink } from "./transcriptLoader";
import type { RenderedSession } from "../types";

const EVENTS = ["session-updated", "session-tool-results", "session-heading", "session-stats"] as const;

type Step =
  | { kind: "open" | "close" | "dispose" }
  | { kind: "answer"; at: number; ok: boolean }
  | { kind: "listen"; at: number; ok: boolean }
  | { kind: "emit"; event: number; seq: number | "newest" };

const step: fc.Arbitrary<Step> = fc.oneof(
  { weight: 3, arbitrary: fc.constant({ kind: "open" as const }) },
  { weight: 1, arbitrary: fc.constant({ kind: "close" as const }) },
  { weight: 1, arbitrary: fc.constant({ kind: "dispose" as const }) },
  { weight: 4, arbitrary: fc.record({ kind: fc.constant("answer" as const), at: fc.nat(3), ok: fc.oneof({ weight: 5, arbitrary: fc.constant(true) }, { weight: 1, arbitrary: fc.constant(false) }) }) },
  { weight: 2, arbitrary: fc.record({ kind: fc.constant("listen" as const), at: fc.nat(3), ok: fc.oneof({ weight: 5, arbitrary: fc.constant(true) }, { weight: 1, arbitrary: fc.constant(false) }) }) },
  { weight: 6, arbitrary: fc.record({ kind: fc.constant("emit" as const), event: fc.nat(EVENTS.length - 1), seq: fc.oneof(fc.constant("newest" as const), fc.nat(6)) }) },
);

/** Lets every promise the step started run as far as it can. */
const flush = async () => {
  for (let i = 0; i < 30; i++) await Promise.resolve();
};

interface Call { cmd: string; args?: Record<string, unknown>; resolve: (v: unknown) => void; reject: (e: Error) => void }

/** One window's backend, every call and subscription answered only when a step says so. */
function harness() {
  const calls: Call[] = [];
  const listens: { resolve: () => void; reject: (e: Error) => void }[] = [];
  const handlers = new Map<string, Set<(p: unknown) => void>>();
  const deps: LoaderDeps = {
    invoke: ((cmd: string, args?: Record<string, unknown>) =>
      new Promise<unknown>((resolve, reject) => calls.push({ cmd, args, resolve, reject }))) as LoaderDeps["invoke"],
    subscribe: (async (event: string, handler: (p: unknown) => void) => {
      await new Promise<void>((resolve, reject) => listens.push({ resolve, reject }));
      const set = handlers.get(event) ?? new Set();
      const registration = (p: unknown) => handler(p);
      set.add(registration);
      handlers.set(event, set);
      return () => set.delete(registration);
    }) as LoaderDeps["subscribe"],
  };
  return { calls, listens, handlers, deps };
}

describe("createTranscriptLoader (properties)", () => {
  it("applies only the newest open's tail, after its render and in arrival order, and nothing once it is left", async () => {
    await fc.assert(
      fc.asyncProperty(fc.array(step, { maxLength: 40 }), async (steps) => {
        const h = harness();
        // The newest open's number while it is still the window's newest, else null; given base 0, the loader
        // numbers opens and closes from 1, and that number is the contract with open_session.
        let counter = 0;
        let newest: number | null = null;
        const loaded = new Set<number>();
        const seqOf = new Map<number, number>();
        const heard = new Map<number, number[]>();
        const applied = new Map<number, number[]>();
        const appliedTokens = new Set<number>();
        const results = new Map<number, Promise<string>>();

        // Recorded, not thrown: the sink runs inside the loader's promises, which would swallow a throw.
        const violations: string[] = [];
        const check = (ok: boolean, what: string) => void (ok || violations.push(what));
        const update = (token: unknown) => {
          const t = token as number;
          const seq = seqOf.get(t)!;
          check(!appliedTokens.has(t), `token ${t} applied twice`);
          appliedTokens.add(t);
          check(seq === newest, `token ${t} of open ${seq} applied while ${newest} is newest`);
          check(loaded.has(seq), `token ${t} applied before open ${seq} was shown`);
          applied.set(seq, [...(applied.get(seq) ?? []), t]);
        };
        const sink: LoaderSink = {
          loaded: (s: RenderedSession) => {
            const seq = Number(s.id);
            check(seq === newest, `open ${seq} shown while ${newest} is newest`);
            loaded.add(seq);
          },
          appended: update as LoaderSink["appended"],
          toolResults: update as LoaderSink["toolResults"],
          retitled: update as LoaderSink["retitled"],
          stats: update as LoaderSink["stats"],
        };
        const loader = createTranscriptLoader(h.deps, sink, 0);
        let token = 0;

        for (const s of steps) {
          switch (s.kind) {
            case "open": {
              const seq = ++counter;
              newest = seq;
              const r = loader.open(`f${seq}`, "p");
              r.catch(() => {});
              results.set(seq, r.catch(() => "failed"));
              break;
            }
            case "close":
            case "dispose":
              counter++;
              newest = null;
              void (s.kind === "close" ? loader.close() : loader.dispose());
              break;
            case "answer": {
              if (h.calls.length === 0) break;
              const [call] = h.calls.splice(s.at % h.calls.length, 1);
              if (call.cmd === "open_session") {
                check(call.args?.filePath === `f${call.args?.openSeq}`, "open_session carries its open's number");
                if (s.ok) call.resolve({ id: String(call.args?.openSeq), turns: [] });
                else call.reject(new Error("no session"));
              } else call.resolve(undefined);
              break;
            }
            case "listen": {
              // Every subscription waiting settles; when `ok` is false, one of them fails.
              const waiting = h.listens.splice(0);
              waiting.forEach((l, i) => (s.ok || i !== s.at % waiting.length ? l.resolve() : l.reject(new Error("listen failed"))));
              break;
            }
            case "emit": {
              const seq: number = s.seq === "newest" ? (newest ?? 0) : s.seq;
              const t = ++token;
              seqOf.set(t, seq);
              const listeners = [...(h.handlers.get(EVENTS[s.event]) ?? [])];
              // What the loader heard while this open was still the window's newest: what must show, in this order.
              if (listeners.length > 0 && seq === newest) heard.set(seq, [...(heard.get(seq) ?? []), t]);
              listeners.forEach((l) => l({ open_seq: seq, update: t }));
              break;
            }
          }
          await flush();
          expect(violations).toEqual([]);
        }

        // Answer everything still pending, so every open settles.
        while (h.calls.length || h.listens.length) {
          h.listens.splice(0).forEach((l) => l.resolve());
          h.calls.splice(0).forEach((c) => c.resolve(c.cmd === "open_session" ? { id: String(c.args?.openSeq), turns: [] } : undefined));
          await flush();
        }
        expect(violations).toEqual([]);
        for (const [seq, r] of results) {
          const outcome = await r;
          expect(outcome === "opened", `open ${seq} said ${outcome}`).toBe(loaded.has(seq));
        }
        for (const seq of loaded) expect(applied.get(seq) ?? [], `open ${seq}`).toEqual(heard.get(seq) ?? []);
      }),
      { numRuns: 1000 },
    );
  });
});
