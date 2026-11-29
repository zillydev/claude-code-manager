/** Index of the highlighted row: the keyed one, else the first, else -1 for no rows. */
export function cursorIndex(keys: string[], active: string | null): number {
  const i = active === null ? -1 : keys.indexOf(active);
  return i >= 0 ? i : keys.length === 0 ? -1 : 0;
}

/** The key `delta` rows from the highlight, wrapping at both ends; null when there are no rows. */
export function stepCursor(keys: string[], active: string | null, delta: number): string | null {
  const n = keys.length;
  if (n === 0) return null;
  return keys[(cursorIndex(keys, active) + delta + n) % n];
}
