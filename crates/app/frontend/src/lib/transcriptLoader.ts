import type { Heading, LiveStats, RenderedSession, RenderedTurn } from "../types";
import type { ToolResultUpdate } from "./toolResults";

type Unlisten = () => void;

export interface LoaderDeps {
  invoke: <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
  /** Subscribe to an event sent to this window; resolves once listening. */
  subscribe: <T>(event: string, handler: (payload: T) => void) => Promise<Unlisten>;
}

export interface LoaderSink {
  loaded: (session: RenderedSession) => void;
  appended: (turns: RenderedTurn[]) => void;
  toolResults: (updates: ToolResultUpdate[]) => void;
  retitled: (heading: Heading) => void;
  stats: (update: LiveStats) => void;
}

/** A live-tail event's payload: one update, stamped with the `openSeq` of the open whose tail sent it. */
export interface TailEvent<T = unknown> {
  open_seq: number;
  update: T;
}

/** Where a loader's open numbers start: random, so a reloaded page, whose previous page's tail still sends to the
 *  window until the new page's first stop lands, never numbers an open as one of that page's. Below 2^52, so every
 *  number stays exact as a JS number and a u64. */
const randomBase = () => Math.floor(Math.random() * 2 ** 52);

/** Opens sessions in one window and applies the live tail of the one it shows. Opens are numbered from `base`, and
 *  the number goes to `open_session`, which stamps it on every tail event: the loader listens once, before its first
 *  open, and applies only the newest open's events, so a late event of a session it left never lands in the next.
 *  The tail starts inside `open_session` and never resends, so what arrives before the opening render is held until
 *  it is shown, then applied in order. A superseded or closed open shows nothing. */
export function createTranscriptLoader(deps: LoaderDeps, sink: LoaderSink, base = randomBase()) {
  let latest = base;
  // The open whose render the sink shows; a tail event applies only to it (or is held while the newest is opening).
  let shown: number | null = null;
  let held: (() => void)[] | null = null;
  let listening: Promise<Unlisten[]> | null = null;

  const listen = () => {
    const tail: [string, (update: never) => void][] = [
      ["session-updated", sink.appended],
      ["session-tool-results", sink.toolResults],
      ["session-heading", sink.retitled],
      ["session-stats", sink.stats],
    ];
    const subscriptions = Promise.allSettled(
      tail.map(([event, handler]) =>
        deps.subscribe<TailEvent>(event, ({ open_seq, update }) => {
          if (open_seq !== latest) return;
          const apply = () => (handler as (update: unknown) => void)(update);
          if (held) held.push(apply);
          else if (open_seq === shown) apply();
        }),
      ),
    ).then((settled) => {
      const offs = settled.flatMap((s) => (s.status === "fulfilled" ? [s.value] : []));
      const failed = settled.find((s) => s.status === "rejected");
      if (!failed) return offs;
      // Drop the ones that did subscribe, so the retry starts from no listeners and delivers each event once.
      offs.forEach((off) => off());
      throw failed.reason;
    });
    // A failed subscription leaves the next open to try again.
    subscriptions.catch(() => {
      if (listening === subscriptions) listening = null;
    });
    return subscriptions;
  };

  const open = async (filePath: string, projectLabel: string, branchUuid?: string): Promise<"opened" | "superseded"> => {
    const openSeq = ++latest;
    const stale = () => openSeq !== latest;
    held = [];
    listening ??= listen();
    await Promise.all([listening, deps.invoke("stop_watching").catch(() => {})]);
    if (stale()) return "superseded";
    let session: RenderedSession;
    try {
      session = await deps.invoke<RenderedSession>("open_session", { filePath, projectLabel, branchUuid, openSeq });
    } catch (e) {
      if (stale()) return "superseded";
      held = null;
      throw e;
    }
    if (stale()) return "superseded";
    shown = openSeq;
    sink.loaded(session);
    const queued = held ?? [];
    held = null;
    queued.forEach((apply) => apply());
    return "opened";
  };

  const close = async () => {
    latest++;
    held = null;
    await deps.invoke("stop_watching").catch(() => {});
  };

  /** Closes and stops listening; a later open listens again. */
  const dispose = async () => {
    const subscriptions = listening;
    listening = null;
    subscriptions?.then((offs) => offs.forEach((off) => off())).catch(() => {});
    await close();
  };

  return { open, close, dispose };
}
