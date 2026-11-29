import { describe, it, expect, vi } from "vitest";
import { createActivityStore } from "./activityStore";
import type { Activity } from "./activity";

const working: Activity = { step: { kind: "working" }, turnSince: 1, stepSince: 1, end: null, background: 0 };

describe("activityStore", () => {
  it("keeps one activity per session", () => {
    const store = createActivityStore();
    expect(store.get("a")).toBeNull();
    store.set("a", working);
    expect(store.get("a")).toBe(working);
    expect(store.get("b")).toBeNull();
    store.clear("a");
    expect(store.get("a")).toBeNull();
  });

  it("tells only the session's listeners, and only on a change", () => {
    const store = createActivityStore();
    const a = vi.fn();
    const b = vi.fn();
    const off = store.subscribe("a", a);
    store.subscribe("b", b);
    store.set("a", working);
    expect(a).toHaveBeenCalledTimes(1);
    expect(b).not.toHaveBeenCalled();
    store.set("a", working);
    expect(a).toHaveBeenCalledTimes(1);
    store.clear("b");
    expect(b).not.toHaveBeenCalled();
    off();
    store.clear("a");
    expect(a).toHaveBeenCalledTimes(1);
  });
});
