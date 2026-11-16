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
