// The one place the frontend waits on a clock: checks.toml allows timers only in this file.
const MIN_MS = 50;

/** Runs `fn` after `ms`, for a delay that is itself the requirement (a "Copied" flash, a retry); returns a cancel. */
export function after(ms: number, fn: () => void): () => void {
  if (ms < MIN_MS) {
    throw new Error(`after(${ms}): a delay this short orders work by waiting; fix the ordering instead`);
  }
  const id = setTimeout(fn, ms);
  return () => clearTimeout(id);
}

/** `fn` once calls have stopped for `ms`, e.g. a search box; `.cancel()` drops a pending call. */
export function debounce<A extends unknown[]>(ms: number, fn: (...args: A) => void) {
  let id: ReturnType<typeof setTimeout> | undefined;
  const call = (...args: A) => {
    clearTimeout(id);
    id = setTimeout(() => fn(...args), ms);
  };
  call.cancel = () => clearTimeout(id);
  return call;
}

const tickers = new Set<() => void>();
let ticking: ReturnType<typeof setInterval> | undefined;

/** Calls `listener` once a second, for a clock on screen; one interval shared by every listener. Returns a stop. */
export function everySecond(listener: () => void): () => void {
  tickers.add(listener);
  ticking ??= setInterval(() => tickers.forEach((l) => l()), 1000);
  return () => {
    tickers.delete(listener);
    if (tickers.size > 0 || ticking === undefined) return;
    clearInterval(ticking);
    ticking = undefined;
  };
}

/** The wall clock in epoch milliseconds, which the host's activity times are read against. */
export const nowMs = (): number => Date.now();
