// @vitest-environment jsdom
import { describe, it, expect, afterEach } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import Modal from "./Modal";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let roots: Root[] = [];
afterEach(() => {
  act(() => roots.forEach((r) => r.unmount()));
  roots = [];
  document.body.innerHTML = "";
});

function draw(props: { holdFocus?: boolean } = {}) {
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  roots.push(root);
  const seen = { closed: 0, outerClicks: 0, outerMenus: 0 };
  act(() =>
    root.render(
      <div onClick={() => seen.outerClicks++} onContextMenu={() => seen.outerMenus++}>
        <Modal onClose={() => seen.closed++} {...props}>
          <div data-card>
            <input data-field />
          </div>
        </Modal>
      </div>,
    ),
  );
  const backdrop = host.querySelector<HTMLElement>("[data-card]")!.parentElement!;
  const card = host.querySelector<HTMLElement>("[data-card]")!;
  return { seen, backdrop, card };
}

/** A real mouse gesture: down and up where they happened, then click on the nearest common ancestor. */
function gesture(down: HTMLElement, up: HTMLElement, clickOn: HTMLElement) {
  const fire = (el: HTMLElement, type: string) => {
    const e = new MouseEvent(type, { bubbles: true, cancelable: true });
    act(() => void el.dispatchEvent(e));
    return e;
  };
  const press = fire(down, "mousedown");
  fire(up, "mouseup");
  fire(clickOn, "click");
  return press;
}

describe("Modal", () => {
  it("closes on a click pressed and released on the backdrop", () => {
    const { seen, backdrop } = draw();
    gesture(backdrop, backdrop, backdrop);
    expect(seen.closed).toBe(1);
  });

  it("stays open for a drag from inside the dialog that ends on the backdrop, and for a click inside", () => {
    const { seen, backdrop, card } = draw();
    gesture(card, backdrop, backdrop);
    gesture(card, card, card);
    expect(seen.closed).toBe(0);
  });

  it("keeps every click from the views it is rendered under", () => {
    const { seen, backdrop, card } = draw();
    gesture(card, card, card);
    gesture(backdrop, backdrop, backdrop);
    expect(seen.outerClicks).toBe(0);
  });

  it("keeps every right-click from the views it is rendered under, with the native menu only in a field", () => {
    const { seen, backdrop, card } = draw();
    const field = card.querySelector<HTMLInputElement>("[data-field]")!;
    const menu = (el: HTMLElement) => {
      const e = new MouseEvent("contextmenu", { bubbles: true, cancelable: true });
      act(() => void el.dispatchEvent(e));
      return e.defaultPrevented;
    };
    expect([menu(backdrop), menu(card), menu(field)]).toEqual([true, true, false]);
    expect(seen.outerMenus).toBe(0);
  });

  it("closes on Esc, but not from a field that keeps its own Esc", () => {
    const { seen, card } = draw();
    const field = card.querySelector<HTMLInputElement>("[data-field]")!;
    field.setAttribute("data-esc-local", "");
    act(() => void field.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true })));
    expect(seen.closed).toBe(0);
    field.removeAttribute("data-esc-local");
    act(() => void field.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true })));
    expect(seen.closed).toBe(1);
  });

  it("gives Esc to the innermost of two", () => {
    const outer = draw();
    const inner = draw();
    act(() => void window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", cancelable: true })));
    expect([outer.seen.closed, inner.seen.closed]).toEqual([0, 1]);
  });

  it("leaves focus where it is on a backdrop press only when it holds the keyboard", () => {
    const plain = draw();
    expect(gesture(plain.backdrop, plain.backdrop, plain.backdrop).defaultPrevented).toBe(false);
    const held = draw({ holdFocus: true });
    expect(gesture(held.backdrop, held.backdrop, held.backdrop).defaultPrevented).toBe(true);
    expect(gesture(held.card, held.card, held.card).defaultPrevented).toBe(false);
  });
});
