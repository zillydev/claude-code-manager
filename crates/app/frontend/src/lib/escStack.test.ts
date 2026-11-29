import { describe, expect, it, vi } from "vitest";
import { createEscStack } from "./escStack";

const esc = (key = "Escape") => {
  const e = { key, defaultPrevented: false, preventDefault: vi.fn(), stopPropagation: vi.fn() };
  e.preventDefault.mockImplementation(() => (e.defaultPrevented = true));
  return e as unknown as KeyboardEvent & { preventDefault: ReturnType<typeof vi.fn> };
};

describe("escStack", () => {
  it("gives Esc to the newest overlay only", () => {
    const s = createEscStack();
    const outer = vi.fn();
    const inner = vi.fn();
    s.push(outer);
    const pop = s.push(inner);
    expect(s.handle(esc())).toBe(true);
    expect(inner).toHaveBeenCalledTimes(1);
    expect(outer).not.toHaveBeenCalled();
    pop();
    s.handle(esc());
    expect(outer).toHaveBeenCalledTimes(1);
  });

  it("marks the key taken, so the pane does not also stop a turn", () => {
    const s = createEscStack();
    s.push(() => {});
    const e = esc();
    s.handle(e);
    expect(e.defaultPrevented).toBe(true);
  });

  it("leaves Esc alone with no overlay open, and other keys always", () => {
    const s = createEscStack();
    expect(s.handle(esc())).toBe(false);
    s.push(() => {});
    expect(s.handle(esc("Enter"))).toBe(false);
  });

  it("leaves an Esc mid-composition to the IME", () => {
    const s = createEscStack();
    const handler = vi.fn();
    s.push(handler);
    expect(s.handle(Object.assign(esc(), { isComposing: true }))).toBe(false);
    expect(s.handle(Object.assign(esc(), { keyCode: 229 }))).toBe(false);
    expect(handler).not.toHaveBeenCalled();
    expect(s.handle(esc())).toBe(true);
  });

  it("leaves Esc to a field that reverts itself", () => {
    const s = createEscStack();
    const close = vi.fn();
    s.push(close);
    const e = esc();
    (e as unknown as { target: unknown }).target = { closest: (sel: string) => (sel === "[data-esc-local]" ? {} : null) };
    expect(s.handle(e)).toBe(false);
    expect(close).not.toHaveBeenCalled();
  });

  it("removes the right handler when overlays close out of order", () => {
    const s = createEscStack();
    const a = vi.fn();
    const b = vi.fn();
    const popA = s.push(a);
    s.push(b);
    popA();
    s.handle(esc());
    expect(b).toHaveBeenCalled();
    expect(a).not.toHaveBeenCalled();
  });
});
