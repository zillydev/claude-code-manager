import { describe, it, expect, vi } from "vitest";
import { createDockMenu, type MenuKey } from "./dockMenu";

const key = (k: string) => ({ key: k, code: k, repeat: false }) as KeyboardEvent;

describe("dockMenu", () => {
  it("holds one menu at a time, a new one replacing the open one", () => {
    const m = createDockMenu();
    const slash = vi.fn<MenuKey>(() => true);
    const model = vi.fn<MenuKey>(() => true);
    m.openMenu("slash", { onKey: slash });
    expect(m.openKind()).toBe("slash");
    m.openMenu("model", { onKey: model });
    expect(m.openKind()).toBe("model");
    expect(m.handleMenuKey(key("ArrowDown"))).toBe(true);
    expect(model).toHaveBeenCalledTimes(1);
    expect(slash).not.toHaveBeenCalled();
  });

  it("closes by kind only when that kind is open, and any menu without one", () => {
    const m = createDockMenu();
    m.openMenu("model", { onKey: () => true });
    m.closeMenu("slash");
    expect(m.openKind()).toBe("model");
    m.closeMenu("model");
    expect(m.openKind()).toBeNull();
    m.openMenu("slash", { onKey: () => true });
    m.closeMenu();
    expect(m.openKind()).toBeNull();
  });

  it("passes on what the open menu's handler returns, and is false with none open", () => {
    const m = createDockMenu();
    expect(m.handleMenuKey(key("Enter"))).toBe(false);
    m.openMenu("slash", { onKey: (e) => e.key === "Tab" });
    expect(m.handleMenuKey(key("Tab"))).toBe(true);
    expect(m.handleMenuKey(key("a"))).toBe(false);
    m.closeMenu();
    expect(m.handleMenuKey(key("Tab"))).toBe(false);
  });

  it("reads a close made by the handler at once, within the same key event", () => {
    const m = createDockMenu();
    m.openMenu("slash", {
      onKey: () => {
        m.closeMenu("slash");
        return false;
      },
    });
    expect(m.handleMenuKey(key("Enter"))).toBe(false);
    expect(m.openKind()).toBeNull();
  });

  it("closes the open menu when the dock's session changes", () => {
    const m = createDockMenu();
    m.menuSession("a");
    m.openMenu("slash", { onKey: () => true });
    m.menuSession("a");
    expect(m.openKind()).toBe("slash");
    m.menuSession("b");
    expect(m.openKind()).toBeNull();
    m.openMenu("model", { onKey: () => true });
    m.menuSession(null);
    expect(m.openKind()).toBeNull();
  });

  it("tells subscribers when the open kind changes, and only then", () => {
    const m = createDockMenu();
    const heard = vi.fn();
    const off = m.subscribe(heard);
    m.closeMenu();
    expect(heard).not.toHaveBeenCalled();
    m.openMenu("slash", { onKey: () => true });
    m.closeMenu("model");
    m.closeMenu("slash");
    expect(heard).toHaveBeenCalledTimes(2);
    off();
    m.openMenu("slash", { onKey: () => true });
    expect(heard).toHaveBeenCalledTimes(2);
  });

  it("swallows the repeats of the key whose handled keydown closed the menu, until a fresh keydown", () => {
    const m = createDockMenu();
    const press = (code: string, repeat: boolean) => m.handleMenuKey({ key: code, code, repeat } as KeyboardEvent);
    m.openMenu("model", { onKey: () => true });
    m.closeMenu("model", { heldCode: "Digit4" });
    expect(press("Digit4", true)).toBe(true);
    expect(press("Digit4", true)).toBe(true);
    expect(press("Digit5", true)).toBe(false);
    expect(press("Digit4", false)).toBe(false);
    expect(press("Digit4", true)).toBe(false);
  });

  it("holds nothing for a close that names no held key, or closes nothing", () => {
    const m = createDockMenu();
    const press = (code: string) => m.handleMenuKey({ key: code, code, repeat: true } as KeyboardEvent);
    m.openMenu("model", { onKey: () => true });
    m.closeMenu();
    expect(press("Enter")).toBe(false);
    m.openMenu("model", { onKey: () => true });
    m.closeMenu("model");
    expect(press("Enter")).toBe(false);
    m.openMenu("model", { onKey: () => true });
    m.closeMenu("slash", { heldCode: "Enter" });
    expect(m.openKind()).toBe("model");
    m.closeMenu("model");
    expect(press("Enter")).toBe(false);
    m.openMenu("model", { onKey: () => true });
    m.closeMenu("model", { heldCode: "KeyP" });
    m.openMenu("model", { onKey: () => false });
    m.closeMenu("model");
    expect(press("KeyP")).toBe(false);
  });
});
