import { describe, it, expect } from "vitest";
import { createTranscriptLoader, type LoaderDeps, type TailEvent } from "./transcriptLoader";
import type { LiveStats, RenderedSession, RenderedTurn } from "../types";

function deferred<T>() {
  let resolve!: (v: T) => void;
  const promise = new Promise<T>((res) => (resolve = res));
  return { promise, resolve };
}

const settle = () => new Promise((r) => setTimeout(r, 0));
const session = (id: string) => ({ id, turns: [] }) as unknown as RenderedSession;
const turn = (text: string) => ({ type: "user", text }) as unknown as RenderedTurn;

/** A window's backend: `open_session` waits until the test resolves it; events reach every current listener. Like
 *  Tauri's listen, a subscription delivers only once it resolves: with `holdSubscribe` each waits in `pending` for the
 *  test to settle it, otherwise it resolves on its own. */
function fakeWindow({ holdSubscribe = false } = {}) {
  // Registrations, not handlers: like Tauri, listening twice with the same callback delivers twice.
  const listeners = new Map<string, Set<{ handler: (p: unknown) => void }>>();
  const opens: { filePath: string; openSeq: number; reply: ReturnType<typeof deferred<RenderedSession>> }[] = [];
  // Every call the loader makes, in order: "subscribe <event>" or the command's name.
  const calls: string[] = [];
  const pending: { event: string; resolve: () => void; reject: (e: Error) => void }[] = [];
  const deps: LoaderDeps = {
    invoke: (async (cmd: string, args?: Record<string, unknown>) => {
      calls.push(cmd);
      if (cmd !== "open_session") return undefined;
      const reply = deferred<RenderedSession>();
      opens.push({ filePath: String(args?.filePath), openSeq: Number(args?.openSeq), reply });
      return reply.promise;
    }) as LoaderDeps["invoke"],
    subscribe: (async (event: string, handler: (p: unknown) => void) => {
      calls.push(`subscribe ${event}`);
      const ready = deferred<void>();
      let failed: Error | null = null;
      pending.push({ event, resolve: () => ready.resolve(), reject: (e) => ((failed = e), ready.resolve()) });
      if (!holdSubscribe) ready.resolve();
      await ready.promise;
      if (failed) throw failed;
      const set = listeners.get(event) ?? new Set();
      const registration = { handler };
      set.add(registration);
      listeners.set(event, set);
      return () => set.delete(registration);
    }) as LoaderDeps["subscribe"],
  };
  /** What the backend tail of open `openSeq` sends. */
  const emit = (event: string, openSeq: number, update: unknown) =>
    listeners.get(event)?.forEach((r) => r.handler({ open_seq: openSeq, update } satisfies TailEvent));
  const subscribers = (event: string) => listeners.get(event)?.size ?? 0;
  const subscribeCalls = () => calls.filter((c) => c.startsWith("subscribe ")).length;
  return { deps, opens, calls, pending, emit, subscribers, subscribeCalls };
}

function recordingSink() {
  const loaded: string[] = [];
  const appended: RenderedTurn[][] = [];
  const stats: LiveStats[] = [];
  return {
    loaded,
    appended,
    stats,
    sink: {
      loaded: (s: RenderedSession) => loaded.push(s.id),
      appended: (t: RenderedTurn[]) => appended.push(t),
      toolResults: () => {},
      retitled: () => {},
      stats: (u: LiveStats) => stats.push(u),
    },
  };
}

/** Opens `filePath` and lets the backend answer with session `id`. */
async function opened(w: ReturnType<typeof fakeWindow>, loader: ReturnType<typeof createTranscriptLoader>, filePath: string, id: string) {
  const opening = loader.open(filePath, "p");
  await settle();
  const pending = w.opens[w.opens.length - 1];
  pending.reply.resolve(session(id));
  expect(await opening).toBe("opened");
  return pending.openSeq;
}

describe("createTranscriptLoader", () => {
  it("never applies the previous page's tail after a reload, though that tail still sends to the window", async () => {
    const w = fakeWindow();
    const before = recordingSink();
    const oldSeq = await opened(w, createTranscriptLoader(w.deps, before.sink), "/a.jsonl", "A");
    // The page reloads: a new loader in the same window, while A's tail is still live in the backend.
    const r = recordingSink();
    const loader = createTranscriptLoader(w.deps, r.sink);
    const opening = loader.open("/b.jsonl", "p");
    await settle();
    w.emit("session-updated", oldSeq, [turn("from A")]);
    const pending = w.opens[w.opens.length - 1];
    expect(pending.openSeq, "the new page numbered its open as the old page's").not.toBe(oldSeq);
    pending.reply.resolve(session("B"));
    expect(await opening).toBe("opened");
    expect(r.loaded).toEqual(["B"]);
    expect(r.appended, "A's turn landed in B").toEqual([]);
  });

  it("shows the opened session and appends its live turns once", async () => {
    const w = fakeWindow();
    const r = recordingSink();
    const loader = createTranscriptLoader(w.deps, r.sink);
    const seq = await opened(w, loader, "/a.jsonl", "A");
    w.emit("session-updated", seq, [turn("hi")]);
    expect(r.loaded).toEqual(["A"]);
    expect(r.appended).toEqual([[turn("hi")]]);
  });

  it("shows what the tail sent while the session was opening, after its opening render", async () => {
    const w = fakeWindow();
    const r = recordingSink();
    const loader = createTranscriptLoader(w.deps, r.sink);
    const opening = loader.open("/new.jsonl", "p");
    await settle();
    const { openSeq, reply } = w.opens[0];
    w.emit("session-updated", openSeq, [turn("first prompt")]);
    w.emit("session-stats", openSeq, { event_count: 1 });
    expect(r.appended).toHaveLength(0);
    reply.resolve(session("NEW"));
    expect(await opening).toBe("opened");
    expect(r.loaded).toEqual(["NEW"]);
    expect(r.appended).toEqual([[turn("first prompt")]]);
    expect(r.stats).toEqual([{ event_count: 1 }]);
    w.emit("session-updated", openSeq, [turn("reply")]);
    expect(r.appended).toHaveLength(2);
  });

  it("drops what the tail of a session it left sends after the next open starts", async () => {
    const w = fakeWindow();
    const r = recordingSink();
    const loader = createTranscriptLoader(w.deps, r.sink);
    const first = await opened(w, loader, "/a.jsonl", "A");
    const opening = loader.open("/b.jsonl", "p");
    await settle();
    w.emit("session-updated", first, [turn("A's late turn")]);
    w.opens[1].reply.resolve(session("B"));
    expect(await opening).toBe("opened");
    w.emit("session-updated", first, [turn("A's later turn")]);
    expect(r.loaded).toEqual(["A", "B"]);
    expect(r.appended).toEqual([]);
  });

  it("listens once, before its first open, and never again as it opens others", async () => {
    const w = fakeWindow();
    const r = recordingSink();
    const loader = createTranscriptLoader(w.deps, r.sink);
    await opened(w, loader, "/a.jsonl", "A");
    expect(w.calls.indexOf("open_session")).toBeGreaterThan(w.calls.lastIndexOf("subscribe session-stats"));
    expect(w.subscribeCalls()).toBe(4);
    await opened(w, loader, "/b.jsonl", "B");
    await loader.close();
    await opened(w, loader, "/c.jsonl", "C");
    expect(w.subscribeCalls()).toBe(4);
    expect(w.subscribers("session-updated")).toBe(1);
  });

  it("asks for the session only once every tail subscription is live, so the first update is not lost", async () => {
    const w = fakeWindow({ holdSubscribe: true });
    const r = recordingSink();
    const loader = createTranscriptLoader(w.deps, r.sink);
    const opening = loader.open("/a.jsonl", "p");
    await settle();
    expect(w.pending.map((p) => p.event)).toEqual(["session-updated", "session-tool-results", "session-heading", "session-stats"]);
    w.pending.slice(0, 3).forEach((p) => p.resolve());
    await settle();
    expect(w.opens).toEqual([]);
    w.pending[3].resolve();
    await settle();
    expect(w.opens).toHaveLength(1);
    w.emit("session-stats", w.opens[0].openSeq, { event_count: 1 });
    w.opens[0].reply.resolve(session("A"));
    expect(await opening).toBe("opened");
    expect(r.stats).toEqual([{ event_count: 1 }]);
  });

  it("drops the subscriptions that worked when one fails, so the next open delivers each event once", async () => {
    const w = fakeWindow({ holdSubscribe: true });
    const r = recordingSink();
    const loader = createTranscriptLoader(w.deps, r.sink);
    const failing = loader.open("/a.jsonl", "p");
    await settle();
    w.pending.forEach((p) => (p.event === "session-heading" ? p.reject(new Error("listen failed")) : p.resolve()));
    await expect(failing).rejects.toThrow("listen failed");
    expect(w.subscribers("session-updated")).toBe(0);
    const opening = loader.open("/a.jsonl", "p");
    await settle();
    w.pending.slice(4).forEach((p) => p.resolve());
    await settle();
    w.opens[0].reply.resolve(session("A"));
    expect(await opening).toBe("opened");
    w.emit("session-updated", w.opens[0].openSeq, [turn("once")]);
    expect(r.appended).toEqual([[turn("once")]]);
  });

  it("keeps the header's figures current as the session grows, until closed", async () => {
    const w = fakeWindow();
    const r = recordingSink();
    const loader = createTranscriptLoader(w.deps, r.sink);
    const seq = await opened(w, loader, "/a.jsonl", "A");
    const update = { stats: { context_tokens: 143_147 }, event_count: 291 } as unknown as LiveStats;
    w.emit("session-stats", seq, update);
    expect(r.stats).toEqual([update]);
    await loader.close();
    w.emit("session-stats", seq, update);
    w.emit("session-updated", seq, [turn("after close")]);
    expect(r.stats).toEqual([update]);
    expect(r.appended).toEqual([]);
  });

  it("stops listening when disposed", async () => {
    const w = fakeWindow();
    const r = recordingSink();
    const loader = createTranscriptLoader(w.deps, r.sink);
    await opened(w, loader, "/a.jsonl", "A");
    await loader.dispose();
    await settle();
    for (const event of ["session-updated", "session-tool-results", "session-heading", "session-stats"]) {
      expect(w.subscribers(event)).toBe(0);
    }
  });

  it("applies only the newer open's tail when a second open starts before the first finishes", async () => {
    const w = fakeWindow();
    const r = recordingSink();
    const loader = createTranscriptLoader(w.deps, r.sink);
    const first = loader.open("/big.jsonl", "p");
    await settle();
    const second = loader.open("/small.jsonl", "p");
    await settle();
    w.opens[0].reply.resolve(session("BIG"));
    w.opens[1].reply.resolve(session("SMALL"));
    const outcomes = [await first, await second];
    expect(w.subscribers("session-updated")).toBe(1);
    w.emit("session-updated", w.opens[0].openSeq, [turn("big")]);
    w.emit("session-updated", w.opens[1].openSeq, [turn("small")]);
    expect(r.appended).toEqual([[turn("small")]]);
    expect(r.loaded).toEqual(["SMALL"]);
    expect(outcomes).toEqual(["superseded", "opened"]);
  });

  it("ignores an older open that finishes after the newer one", async () => {
    const w = fakeWindow();
    const r = recordingSink();
    const loader = createTranscriptLoader(w.deps, r.sink);
    const first = loader.open("/big.jsonl", "p");
    await settle();
    const second = loader.open("/small.jsonl", "p");
    await settle();
    w.opens[1].reply.resolve(session("SMALL"));
    await second;
    w.opens[0].reply.resolve(session("BIG"));
    const outcome = await first;
    expect(r.loaded).toEqual(["SMALL"]);
    expect(outcome).toBe("superseded");
  });

  it("shows nothing when closed while an open is pending", async () => {
    const w = fakeWindow();
    const r = recordingSink();
    const loader = createTranscriptLoader(w.deps, r.sink);
    const opening = loader.open("/a.jsonl", "p");
    await settle();
    w.emit("session-updated", w.opens[0].openSeq, [turn("held")]);
    await loader.close();
    w.opens[0].reply.resolve(session("A"));
    const outcome = await opening;
    expect(r.loaded).toEqual([]);
    expect(r.appended).toEqual([]);
    expect(outcome).toBe("superseded");
  });

  it("shows nothing live in a frozen branch view", async () => {
    const w = fakeWindow();
    const r = recordingSink();
    const loader = createTranscriptLoader(w.deps, r.sink);
    const live = await opened(w, loader, "/a.jsonl", "A");
    const opening = loader.open("/a.jsonl", "p", "some-uuid");
    await settle();
    w.opens[1].reply.resolve(session("A"));
    expect(await opening).toBe("opened");
    w.emit("session-updated", live, [turn("live branch")]);
    expect(r.appended).toEqual([]);
  });

  it("reports a failed open and applies nothing it held", async () => {
    const w = fakeWindow();
    const r = recordingSink();
    const loader = createTranscriptLoader(w.deps, r.sink);
    const opening = loader.open("/gone.jsonl", "p");
    await settle();
    w.opens[0].reply.resolve(Promise.reject(new Error("no session")) as unknown as RenderedSession);
    await expect(opening).rejects.toThrow("no session");
    expect(r.loaded).toEqual([]);
  });
});
