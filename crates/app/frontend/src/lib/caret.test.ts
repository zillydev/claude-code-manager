import { describe, expect, it } from "vitest";
import { CARET_CENTRE_EM, CARET_HEIGHT_EM, caretRect, revealedScrollTop, selectionBands } from "./caret";

const place = { baseline: 30, left: 12, fontSize: 10, scrollTop: 0, scrollLeft: 0, viewTop: 0, viewBottom: 100 };

describe("caretRect", () => {
  it("centres a caret 1.2 ems tall on the capitals, above the baseline", () => {
    const r = caretRect(place)!;
    expect(r.height).toBeCloseTo(CARET_HEIGHT_EM * 10);
    expect(r.top + r.height / 2).toBeCloseTo(30 - CARET_CENTRE_EM * 10);
    expect(r.left).toBe(12);
  });

  it("reaches as far below the baseline as a descender, not into the next line", () => {
    const r = caretRect(place)!;
    const below = r.top + r.height - 30;
    expect(below).toBeGreaterThan(0);
    expect(below).toBeLessThan(0.3 * 10);
  });

  it("moves with the box's scroll", () => {
    const r = caretRect({ ...place, scrollTop: 5, scrollLeft: 2 })!;
    expect(r.top).toBeCloseTo(caretRect(place)!.top - 5);
    expect(r.left).toBe(10);
  });

  it("hides when the caret's line is scrolled out of the box", () => {
    expect(caretRect({ ...place, scrollTop: 40 })).toBeNull();
    expect(caretRect({ ...place, baseline: 140 })).toBeNull();
  });
});

describe("selectionBands", () => {
  const v = { fontSize: 10, lineHeight: 20, scrollTop: 0, scrollLeft: 0, viewTop: 0, viewBottom: 200 };

  it("draws one band per line, as wide as the selected text and as tall as the line, so they join", () => {
    const bands = selectionBands([{ left: 5, width: 40, baseline: 30 }, { left: 0, width: 25, baseline: 50 }], v);
    expect(bands.map((b) => b.width)).toEqual([40, 25]);
    expect(bands[0].height).toBe(20);
    expect(bands[0].top + bands[0].height).toBeCloseTo(bands[1].top);
  });

  it("centres a band on the letters, as the caret is", () => {
    const [b] = selectionBands([{ left: 0, width: 10, baseline: 30 }], v);
    expect(b.top + b.height / 2).toBeCloseTo(30 - CARET_CENTRE_EM * 10);
  });

  it("gives a selected empty line a small block", () => {
    expect(selectionBands([{ left: 0, width: 0, baseline: 30 }], v)[0].width).toBeCloseTo(3);
  });

  it("clips a band to the box's visible area and drops one scrolled out", () => {
    const bands = selectionBands([{ left: 0, width: 10, baseline: 30 }, { left: 0, width: 10, baseline: 250 }], { ...v, viewTop: 22 });
    expect(bands).toHaveLength(1);
    expect(bands[0].top).toBe(22);
  });
});

describe("revealedScrollTop", () => {
  it("scrolls down to a caret's line below the view, up to one above it, and not at all to one inside it", () => {
    expect(revealedScrollTop({ top: 144, bottom: 168 }, 0, 126)).toBe(42);
    expect(revealedScrollTop({ top: 0, bottom: 24 }, 42, 126)).toBe(0);
    expect(revealedScrollTop({ top: 48, bottom: 72 }, 20, 126)).toBe(20);
  });
});
