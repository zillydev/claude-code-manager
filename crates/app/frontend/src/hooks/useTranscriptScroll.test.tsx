// @vitest-environment jsdom
import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { useTranscriptScroll, type TranscriptScroll } from "./useTranscriptScroll";
import { useFind, type UseFind } from "./useFind";
import { DEFAULT_MODE, modeById, type AppearanceMode } from "../lib/appearance";
import { savePosition } from "../lib/scrollMemory";
import type { FindMatch } from "../lib/findMatches";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

// Find's painting needs CSS highlights, which jsdom lacks: the DOM side answers `h.dom` and counts scrolls.
const h = vi.hoisted(() => ({ dom: [] as FindMatch[], scrolls: 0 }));
vi.mock("../lib/findPaint", () => ({
  clearHighlights: () => {},
  domMatches: () => h.dom,
  gutterMarks: () => [],
  paintHighlights: (_c: unknown, matches: unknown[]) => (matches.length ? ({} as Range) : null),
  rerasterize: () => () => {},
  scrollMatchIntoView: () => void h.scrolls++,
}));
const match = (turnIndex: number): FindMatch => ({
  segId: `${turnIndex}:assistant-text`,
  turnIndex,
  blockIndex: null,
  field: "assistant-text",
  start: 0,
  end: 1,
});

// jsdom has no layout: each turn sits at its `data-y` in the content, the scroller is a 500px viewport at the top of
// the page, and scrollTop is a plain stored number. The ResizeObserver reports a resize of the element a test names.
const observed: { target: Element; callback: () => void }[] = [];
class FakeResizeObserver {
  constructor(readonly callback: () => void) {}
  observe(target: Element) {
    observed.push({ target, callback: this.callback });
  }
  disconnect() {
    for (let i = observed.length - 1; i >= 0; i--) if (observed[i].callback === this.callback) observed.splice(i, 1);
  }
}
/** The content re-measuring itself, or with `"viewport"` the scroller's own box changing (the dock growing). */
const resize = (what: "content" | "viewport" = "content") =>
  act(() => {
    const target = what === "viewport" ? scroller : scroller.querySelector("[data-content]");
    for (const o of observed) if (o.target === target) o.callback();
  });

const scrollTops = new WeakMap<Element, number>();
const isScroller = (el: Element) => el.hasAttribute("data-scroller");
beforeAll(() => {
  Object.defineProperty(HTMLElement.prototype, "scrollTop", {
    configurable: true,
    get(this: HTMLElement) {
      return scrollTops.get(this) ?? 0;
    },
    set(this: HTMLElement, v: number) {
      scrollTops.set(this, v);
    },
  });
  Object.defineProperty(HTMLElement.prototype, "clientHeight", {
    configurable: true,
    get(this: HTMLElement) {
      return isScroller(this) ? 500 : 0;
    },
  });
  Object.defineProperty(HTMLElement.prototype, "scrollHeight", { configurable: true, get: () => 5000 });
  HTMLElement.prototype.scrollIntoView = () => {};
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    const y = this.dataset.y;
    const top = y === undefined ? 0 : Number(y) - (this.closest("[data-scroller]")?.scrollTop ?? 0);
    const height = y === undefined ? 500 : 100;
    return { top, bottom: top + height, height, left: 0, right: 0, width: 0, x: 0, y: top, toJSON() {} } as DOMRect;
  });
});
afterAll(() => {
  for (const p of ["scrollTop", "clientHeight", "scrollHeight"]) delete (HTMLElement.prototype as never)[p];
  vi.restoreAllMocks();
});

const TURNS: never[] = [];
let scroll: TranscriptScroll;
let find: UseFind;
/** The scroller and its turns at the given content offsets, as Transcript lays them out, with find beside it. */
function View({
  ys,
  hasLane = false,
  mode = DEFAULT_MODE,
}: {
  ys: Record<string, number>;
  hasLane?: boolean;
  mode?: AppearanceMode;
}) {
  const s = useTranscriptScroll({
    sessionId: "s1",
    viewingBranch: false,
    visible: true,
    turns: TURNS,
    visibleTurns: TURNS,
    mode,
    hasLane,
  });
  scroll = s;
  find = useFind(s.turnsRef, TURNS, mode, s.keptTop);
  return (
    <div>
      <div ref={s.turnsRef} data-scroller>
        <div ref={s.contentRef} data-content>
          {Object.entries(ys).map(([uuid, y]) => (
            <div key={uuid} data-msg-uuids={uuid} data-y={y} />
          ))}
        </div>
        <div ref={s.bottomRef} />
      </div>
    </div>
  );
}

let root: Root;
let host: HTMLElement;
let scroller: HTMLElement;
const draw = (ys: Record<string, number>, hasLane = false, mode = DEFAULT_MODE) =>
  act(() => root.render(<View ys={ys} hasLane={hasLane} mode={mode} />));
/** Where turn `uuid` starts relative to the top of the view. */
const topOf = (uuid: string) => scroller.querySelector<HTMLElement>(`[data-msg-uuids="${uuid}"]`)!.getBoundingClientRect().top;

beforeEach(() => {
  vi.stubGlobal("ResizeObserver", FakeResizeObserver);
  observed.length = 0;
  h.scrolls = 0;
  const stored = new Map<string, string>();
  vi.stubGlobal("localStorage", {
    getItem: (k: string) => stored.get(k) ?? null,
    setItem: (k: string, v: string) => void stored.set(k, v),
  });
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
  vi.unstubAllGlobals();
});
const mount = (ys: Record<string, number>) => {
  draw(ys);
  scroller = host.querySelector<HTMLElement>("[data-scroller]")!;
};

describe("useTranscriptScroll", () => {
  it("holds a restored position while bodies above it re-measure, until the reader scrolls", () => {
    savePosition("s1", { uuid: "b", offset: 20 });
    mount({ a: 0, b: 1000, c: 2000 });
    expect(topOf("b")).toBe(-20);
    // A clamped body above `b` grows its "show all" toggle after its own effects, once the restore has run.
    draw({ a: 0, b: 1011, c: 2011 });
    resize();
    expect(topOf("b")).toBe(-20);
    act(() => scroller.parentElement!.dispatchEvent(new WheelEvent("wheel")));
    draw({ a: 0, b: 1022, c: 2022 });
    resize();
    expect(topOf("b")).toBe(-9);
  });

  it("lets go of a held position when something outside the area scrolls the view", () => {
    savePosition("s1", { uuid: "b", offset: 20 });
    mount({ a: 0, b: 1000, c: 2000 });
    expect(topOf("b")).toBe(-20);
    // A find step or the dock's PageUp scrolls the view with no gesture inside the transcript area.
    act(() => {
      scroller.scrollTop = 600;
      scroller.dispatchEvent(new Event("scroll"));
    });
    draw({ a: 0, b: 1011, c: 2011 });
    resize();
    expect(scroller.scrollTop).toBe(600);
  });

  it("keeps the top turn put across a lane toggle and the re-measures that follow it", () => {
    savePosition("s1", { uuid: "b", offset: 20 });
    mount({ a: 0, b: 1000, c: 2000 });
    act(() => scroller.parentElement!.dispatchEvent(new WheelEvent("wheel")));
    draw({ a: 0, b: 1030, c: 2030 }, true);
    expect(topOf("b")).toBe(-20);
    draw({ a: 0, b: 1041, c: 2041 }, true);
    resize();
    expect(topOf("b")).toBe(-20);
  });

  it("keeps a jump's message where the jump put it as its content re-measures, and leaves it when the viewport resizes", () => {
    mount({ a: 0, b: 1000, c: 2000 });
    const el = scroller.querySelector<HTMLElement>('[data-msg-uuids="b"]')!;
    const centre = vi.spyOn(el, "scrollIntoView");
    act(() => scroll.holdJump({ el, top: 0, step: false }));
    expect(centre).toHaveBeenCalledTimes(1);
    // An image above it decodes: the message moves down the content and the hold follows it.
    resize();
    expect(centre).toHaveBeenCalledTimes(2);
    // The composer dock grows a line or a card: only the viewport changes, and the view stays where it was.
    resize("viewport");
    resize("viewport");
    expect(centre).toHaveBeenCalledTimes(2);
  });

  it("leaves the find match where a mode switch kept the top turn", () => {
    savePosition("s1", { uuid: "b", offset: 20 });
    mount({ a: 0, b: 1000, c: 2000 });
    h.dom = [match(2)];
    act(() => find.openBar("x"));
    const scrolls = h.scrolls;
    h.dom = [match(1)];
    draw({ a: 0, b: 1030, c: 2030 }, false, modeById("conversation"));
    expect(topOf("b")).toBe(-20);
    expect(h.scrolls).toBe(scrolls);
  });

  it("brings the find match into view when the new mode drops the top turn", () => {
    savePosition("s1", { uuid: "tool", offset: 20 });
    mount({ a: 0, tool: 1000, c: 2000 });
    h.dom = [match(2)];
    act(() => find.openBar("x"));
    const scrolls = h.scrolls;
    h.dom = [match(1)];
    draw({ a: 0, c: 1000 }, false, modeById("conversation"));
    expect(h.scrolls).toBe(scrolls + 1);
  });
});
