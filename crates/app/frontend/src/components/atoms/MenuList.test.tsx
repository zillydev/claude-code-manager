// @vitest-environment jsdom
import { describe, it, expect, vi, afterEach } from "vitest";
import { act, createRef, type KeyboardEvent, type MutableRefObject } from "react";
import { createRoot, type Root } from "react-dom/client";
import MenuList, { type MenuItem, type PickHow } from "./MenuList";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
// jsdom lays nothing out.
Element.prototype.scrollIntoView = () => {};

let roots: Root[] = [];
afterEach(() => {
  act(() => roots.forEach((r) => r.unmount()));
  roots = [];
  document.body.innerHTML = "";
});

const item = (key: string, selected = false): MenuItem => ({ key, node: key, selected, onSelect: () => {}, data: { "data-row": key } });

function draw(props: Partial<Parameters<typeof MenuList>[0]> = {}) {
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  roots.push(root);
  const render = (p: Partial<Parameters<typeof MenuList>[0]>) =>
    act(() => root.render(<MenuList items={() => [item("a", true), item("b"), item("c")]} query="" empty="none" onClose={() => {}} {...props} {...p} />));
  render({});
  const row = (k: string) => host.querySelector<HTMLButtonElement>(`[data-row="${k}"]`)!;
  return { host, row, render };
}

const press = (keyRef: MutableRefObject<((e: KeyboardEvent) => void) | null>, key: string) =>
  act(() => keyRef.current!({ key, preventDefault: () => {} } as KeyboardEvent));

describe("MenuList", () => {
  it("draws the ✓ column unless told not to", () => {
    expect(draw().row("a").textContent).toBe("✓a");
    expect(draw({ checks: false }).row("a").textContent).toBe("a");
  });

  it("marks the highlighted row, the first by default", () => {
    const { row } = draw();
    expect(row("a").hasAttribute("data-active")).toBe(true);
    expect(row("b").hasAttribute("data-active")).toBe(false);
  });

  it("draws an owner's held highlight, none for null, and tells it when the pointer moves", () => {
    const onActive = vi.fn();
    const { row, render } = draw({ active: null, onActive });
    expect(["a", "b", "c"].filter((k) => row(k).hasAttribute("data-active"))).toEqual([]);
    render({ active: "c", onActive });
    expect(row("c").hasAttribute("data-active")).toBe(true);
    act(() => row("b").dispatchEvent(new MouseEvent("mousemove", { bubbles: true })));
    expect(onActive).toHaveBeenCalledWith("b");
  });

  it("follows the pointer on a move, not when a row appears under a resting one", () => {
    const { row } = draw();
    act(() => row("b").dispatchEvent(new MouseEvent("mouseover", { bubbles: true })));
    expect(row("a").hasAttribute("data-active")).toBe(true);
    act(() => row("b").dispatchEvent(new MouseEvent("mousemove", { bubbles: true })));
    expect(row("b").hasAttribute("data-active")).toBe(true);
  });

  it("says how a row was picked, and leaves Tab alone with pickOnTab false", () => {
    const picks: [string, PickHow][] = [];
    const keyRef = createRef<((e: KeyboardEvent) => void) | null>() as MutableRefObject<((e: KeyboardEvent) => void) | null>;
    const { row } = draw({ keyRef, onPick: (it, how) => picks.push([it.key, how]) });
    press(keyRef, "Enter");
    press(keyRef, "ArrowDown");
    press(keyRef, "Tab");
    act(() => row("c").click());
    expect(picks).toEqual([["a", "enter"], ["b", "tab"], ["c", "click"]]);
    const off: string[] = [];
    draw({ keyRef, pickOnTab: false, onPick: (it) => off.push(it.key) });
    press(keyRef, "Tab");
    expect(off).toEqual([]);
  });

  it("with keepFocus, a press on a row leaves focus in the input that drives the list", () => {
    const input = document.createElement("textarea");
    document.body.append(input);
    input.focus();
    const { row } = draw({ keepFocus: true });
    const down = new MouseEvent("mousedown", { bubbles: true, cancelable: true });
    act(() => row("b").dispatchEvent(down));
    expect(down.defaultPrevented).toBe(true);
    const plain = draw().row("b");
    const free = new MouseEvent("mousedown", { bubbles: true, cancelable: true });
    act(() => plain.dispatchEvent(free));
    expect(free.defaultPrevented).toBe(false);
  });
});
