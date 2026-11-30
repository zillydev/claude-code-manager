// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { observeContentResize } from "./contentResize";

// jsdom has no ResizeObserver: this one records what is observed and lets a test report a resize.
const observers: FakeResizeObserver[] = [];
class FakeResizeObserver {
  observed = new Set<Element>();
  constructor(readonly callback: () => void) {
    observers.push(this);
  }
  observe(el: Element) {
    this.observed.add(el);
  }
  unobserve(el: Element) {
    this.observed.delete(el);
  }
  disconnect() {
    this.observed.clear();
  }
  resize(el: Element) {
    if (this.observed.has(el)) this.callback();
  }
}

// MutationObserver records are delivered as a microtask.
const mutations = () => new Promise((r) => setTimeout(r, 0));

let scroller: HTMLElement;
beforeEach(() => {
  vi.stubGlobal("ResizeObserver", FakeResizeObserver);
  observers.length = 0;
  scroller = document.createElement("div");
  scroller.innerHTML = "<div id=content></div><div id=bottom></div>";
  document.body.append(scroller);
});
afterEach(() => {
  vi.unstubAllGlobals();
  document.body.innerHTML = "";
});

describe("observeContentResize", () => {
  it("reports the scroller and the content inside it growing, as an image decoding does", () => {
    const onResize = vi.fn();
    observeContentResize(scroller, onResize);
    observers[0].resize(scroller);
    observers[0].resize(scroller.querySelector("#content")!);
    expect(onResize).toHaveBeenCalledTimes(2);
  });

  it("follows children added and removed later", async () => {
    const onResize = vi.fn();
    observeContentResize(scroller, onResize);
    const added = document.createElement("div");
    scroller.append(added);
    const gone = scroller.querySelector("#bottom")!;
    gone.remove();
    await mutations();
    expect(observers[0].observed.has(added)).toBe(true);
    expect(observers[0].observed.has(gone)).toBe(false);
    observers[0].resize(added);
    expect(onResize).toHaveBeenCalledTimes(1);
  });

  it("stops observing on stop", async () => {
    const onResize = vi.fn();
    const stop = observeContentResize(scroller, onResize);
    stop();
    scroller.append(document.createElement("div"));
    await mutations();
    expect(observers[0].observed.size).toBe(0);
    observers[0].resize(scroller);
    expect(onResize).not.toHaveBeenCalled();
  });
});
