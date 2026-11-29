import { describe, expect, it } from "vitest";
import { cursorIndex, stepCursor } from "./menuList";

const keys = ["a", "b", "c"];

describe("cursorIndex", () => {
  it("finds the highlighted key", () => expect(cursorIndex(keys, "b")).toBe(1));
  it("falls back to the first row when the key is gone or unset", () => {
    expect(cursorIndex(keys, "z")).toBe(0);
    expect(cursorIndex(keys, null)).toBe(0);
  });
  it("is -1 for an empty list", () => expect(cursorIndex([], "a")).toBe(-1));
  it("keeps the key across a query that reorders or narrows", () => {
    expect(cursorIndex(["c", "b"], "b")).toBe(1);
  });
});

describe("stepCursor", () => {
  it("moves down and wraps to the top", () => {
    expect(stepCursor(keys, "a", 1)).toBe("b");
    expect(stepCursor(keys, "c", 1)).toBe("a");
  });
  it("moves up and wraps to the bottom", () => {
    expect(stepCursor(keys, "b", -1)).toBe("a");
    expect(stepCursor(keys, "a", -1)).toBe("c");
  });
  it("starts from the first row when nothing is highlighted", () => {
    expect(stepCursor(keys, null, 1)).toBe("b");
  });
  it("returns null for an empty list", () => expect(stepCursor([], null, 1)).toBeNull());
});
