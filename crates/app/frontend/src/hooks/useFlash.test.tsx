// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { useFlash } from "./useFlash";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | null = null;
let shown: ReturnType<typeof useFlash<string>>;

function Probe() {
  shown = useFlash<string>(1000);
  return null;
}

beforeEach(() => {
  vi.useFakeTimers();
  root = createRoot(document.createElement("div"));
  act(() => root!.render(<Probe />));
});

afterEach(() => {
  act(() => root?.unmount());
  root = null;
  vi.useRealTimers();
});

const value = () => shown[0];
const flash = (v: string) => act(() => shown[1](v));
const hold = (v: string | null) => act(() => shown[2](v));
const wait = (ms: number) => act(() => void vi.advanceTimersByTime(ms));

describe("useFlash", () => {
  it("shows a flashed value for its time, then clears it", () => {
    flash("a");
    expect(value()).toBe("a");
    wait(999);
    expect(value()).toBe("a");
    wait(1);
    expect(value()).toBeNull();
  });

  it("restarts the clock on a second flash, so the first one's clear never cuts it short", () => {
    flash("a");
    wait(600);
    flash("b");
    wait(600);
    expect(value()).toBe("b");
    wait(400);
    expect(value()).toBeNull();
    expect(vi.getTimerCount()).toBe(0);
  });

  it("keeps a held value until the next call, cancelling a pending clear", () => {
    flash("a");
    hold("busy");
    wait(5000);
    expect(value()).toBe("busy");
    expect(vi.getTimerCount()).toBe(0);
    flash("done");
    wait(1000);
    expect(value()).toBeNull();
  });

  it("cancels its clear on unmount", () => {
    flash("a");
    expect(vi.getTimerCount()).toBe(1);
    act(() => root!.unmount());
    root = null;
    expect(vi.getTimerCount()).toBe(0);
  });
});
