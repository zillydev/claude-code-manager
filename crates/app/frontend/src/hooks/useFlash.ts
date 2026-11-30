import { useCallback, useEffect, useRef, useState } from "react";
import { after } from "../lib/time";

const idle = () => {};

/**
 * A value shown for `ms` and then cleared, such as a "copied ✓" confirmation. `flash(v)` shows `v` and restarts the
 * clock; `hold(v)` shows `v` until the next call. Unmounting cancels a pending clear.
 */
export function useFlash<T>(ms: number): [T | null, (value: T) => void, (value: T | null) => void] {
  const [value, setValue] = useState<T | null>(null);
  const cancel = useRef(idle);
  useEffect(() => () => cancel.current(), []);
  const hold = useCallback((v: T | null) => {
    cancel.current();
    cancel.current = idle;
    setValue(v);
  }, []);
  const flash = useCallback(
    (v: T) => {
      hold(v);
      cancel.current = after(ms, () => {
        cancel.current = idle;
        setValue(null);
      });
    },
    [ms, hold],
  );
  return [value, flash, hold];
}
