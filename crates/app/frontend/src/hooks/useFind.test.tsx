// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, useRef } from "react";
import { createRoot, type Root } from "react-dom/client";
import { useFind, type UseFind } from "./useFind";
import { DEFAULT_MODE, modeById, type AppearanceMode } from "../lib/appearance";
import type { FindMatch } from "../lib/findMatches";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

// Painting needs layout and CSS highlights, which jsdom lacks: the DOM side answers `h.dom` and records each scroll.
const h = vi.hoisted(() => ({ dom: [] as FindMatch[], scrolls: 0 }));
vi.mock("../lib/findPaint", () => ({
  clearHighlights: () => {},
  domMatches: () => h.dom,
  gutterMarks: () => [],
  paintHighlights: (_c: unknown, matches: unknown[]) => (matches.length ? ({} as Range) : null),
  rerasterize: () => () => {},
  scrollMatchIntoView: () => void h.scrolls++,
}));

const match = (turnIndex: number, start = 0): FindMatch => ({
  segId: `${turnIndex}:assistant-text`,
  turnIndex,
  blockIndex: null,
  field: "assistant-text",
  start,
  end: start + 1,
});

const TURNS: never[] = [];
let find: UseFind;
// The scroll hook kept the top turn across each switch; `useTranscriptScroll.test.tsx` covers a switch that doesn't.
const KEPT_TOP = { current: true };
function View({ mode }: { mode: AppearanceMode }) {
  const ref = useRef<HTMLDivElement>(null);
  find = useFind(ref, TURNS, mode, KEPT_TOP);
  return <div ref={ref} />;
}

let root: Root;
let host: HTMLElement;
const draw = (mode: AppearanceMode) => act(() => root.render(<View mode={mode} />));
beforeEach(() => {
  vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
  h.scrolls = 0;
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
  vi.unstubAllGlobals();
});

describe("useFind", () => {
  it("leaves the scroll to the view across a mode switch that re-indexes the matches, and scrolls on the next step", () => {
    h.dom = [match(3), match(5)];
    draw(DEFAULT_MODE);
    act(() => find.openBar("x"));
    expect(h.scrolls).toBe(1);
    // The new mode hides a turn above both matches, so they come back under other indices.
    h.dom = [match(2), match(4)];
    draw(modeById("conversation"));
    expect(h.scrolls).toBe(1);
    act(() => find.next());
    expect(find.activeIndex).toBe(1);
    expect(h.scrolls).toBe(2);
  });
});
