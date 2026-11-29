import { describe, it, expect } from "vitest";
import { menuShift, menuSide } from "./menuSide";

// A 600px-tall list, with a row's ⋯ button somewhere inside it.
const bounds = { top: 0, bottom: 600 };
const trigger = (top: number) => ({ top, bottom: top + 20 });

describe("menuSide", () => {
  it("opens downward, uncapped, when the menu fits below the trigger", () => {
    // Capping a menu to its own measured height rounds it down a fraction and draws a scrollbar.
    expect(menuSide(trigger(100), 150, bounds)).toEqual({ up: false, maxHeight: null });
  });

  it("opens upward for a row near the bottom, where the list would cut the menu off", () => {
    expect(menuSide(trigger(520), 150, bounds)).toEqual({ up: true, maxHeight: null });
  });

  it("stays downward for a row near the top, where there is no room above either", () => {
    expect(menuSide(trigger(10), 150, bounds).up).toBe(false);
  });

  it("takes the roomier side and caps the height when the menu fits neither", () => {
    // 420 below the trigger, 160 above: down, scrolling within what's left.
    expect(menuSide(trigger(160), 500, bounds)).toEqual({ up: false, maxHeight: 416 });
  });

  it("caps against the space above when that is the roomier side", () => {
    // 440 above the trigger, 140 below.
    expect(menuSide(trigger(440), 500, bounds)).toEqual({ up: true, maxHeight: 436 });
  });

  it("measures from the clipping element, not from zero", () => {
    const list = { top: 200, bottom: 500 };
    expect(menuSide(trigger(420), 120, list)).toEqual({ up: true, maxHeight: null });
  });
});

describe("menuShift", () => {
  // The main pane beside a 320px sidebar in a 700px window.
  const pane = { left: 320, right: 700 };

  it("leaves a menu that fits where it is", () => {
    expect(menuShift({ left: 400, right: 626 }, pane)).toBe(0);
  });

  it("moves a right-aligned menu that would reach under the sidebar back into the pane", () => {
    expect(menuShift({ left: 251, right: 477 }, pane)).toBe(73);
  });

  it("moves a menu crossing the right edge left, never past the left edge", () => {
    expect(menuShift({ left: 500, right: 760 }, pane)).toBe(-64);
    expect(menuShift({ left: 330, right: 760 }, pane)).toBe(-6);
  });
});
