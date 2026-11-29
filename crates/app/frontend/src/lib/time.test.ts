import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { everySecond } from "./time";

describe("everySecond", () => {
  beforeEach(() => void vi.useFakeTimers());
  afterEach(() => void vi.useRealTimers());

  it("runs one interval for every listener and stops it with the last", () => {
    const a = vi.fn();
    const b = vi.fn();
    const stopA = everySecond(a);
    const stopB = everySecond(b);
    expect(vi.getTimerCount()).toBe(1);
    vi.advanceTimersByTime(2000);
    expect([a.mock.calls.length, b.mock.calls.length]).toEqual([2, 2]);
    stopA();
    expect(vi.getTimerCount()).toBe(1);
    vi.advanceTimersByTime(1000);
    expect([a.mock.calls.length, b.mock.calls.length]).toEqual([2, 3]);
    stopB();
    expect(vi.getTimerCount()).toBe(0);
    stopB();
    expect(vi.getTimerCount()).toBe(0);
  });

  it("starts again after the last listener left", () => {
    everySecond(() => {})();
    const c = vi.fn();
    const stop = everySecond(c);
    vi.advanceTimersByTime(1000);
    expect(c).toHaveBeenCalledTimes(1);
    stop();
  });
});
