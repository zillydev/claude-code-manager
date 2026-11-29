import { describe, it, expect } from "vitest";
import { PANE_MIN, SIDEBAR_MAX, SIDEBAR_MIN, draggedWidth, sidebarWidthFor } from "./sidebarWidth";

describe("sidebarWidthFor", () => {
  it("keeps the wanted width while the pane has room", () => {
    expect(sidebarWidthFor(320, 1400)).toBe(320);
    expect(sidebarWidthFor(SIDEBAR_MAX, 1400)).toBe(SIDEBAR_MAX);
  });

  it("caps a wide sidebar so a small window keeps the pane usable", () => {
    expect(sidebarWidthFor(SIDEBAR_MAX, 700)).toBe(700 - PANE_MIN);
  });

  it("never goes past its own bounds", () => {
    expect(sidebarWidthFor(900, 2000)).toBe(SIDEBAR_MAX);
    expect(sidebarWidthFor(50, 1400)).toBe(SIDEBAR_MIN);
    expect(sidebarWidthFor(SIDEBAR_MAX, 400)).toBe(SIDEBAR_MIN);
  });
});

describe("draggedWidth", () => {
  it("saves a drag that stays below the window's cap", () => {
    expect(draggedWidth(250, SIDEBAR_MAX, 700)).toBe(250);
    expect(draggedWidth(450, 300, 1400)).toBe(450);
  });

  it("keeps a wider saved width when the drag reaches the cap", () => {
    expect(draggedWidth(361, SIDEBAR_MAX, 700)).toBe(SIDEBAR_MAX);
    expect(draggedWidth(SIDEBAR_MIN, SIDEBAR_MAX, 600)).toBe(SIDEBAR_MAX);
  });

  it("saves the cap when the saved width was narrower", () => {
    expect(draggedWidth(500, 250, 700)).toBe(700 - PANE_MIN);
  });
});
