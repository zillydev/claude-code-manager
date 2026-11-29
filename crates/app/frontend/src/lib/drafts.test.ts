import { describe, expect, it, vi } from "vitest";
import { createDrafts, type DraftStorage } from "./drafts";

function memory(seed: Record<string, string> = {}): DraftStorage & { data: Map<string, string> } {
  const data = new Map(Object.entries(seed));
  return {
    data,
    getItem: (k) => data.get(k) ?? null,
    setItem: (k, v) => void data.set(k, v),
    removeItem: (k) => void data.delete(k),
    key: (i) => [...data.keys()][i] ?? null,
    get length() {
      return data.size;
    },
  };
}

const DAY = 24 * 60 * 60 * 1000;

describe("drafts", () => {
  it("keeps a draft across a new store over the same storage, as a restart does", () => {
    const s = memory();
    createDrafts(s, () => 1000).set("a", "hello");
    expect(createDrafts(s, () => 2000).text("a")).toBe("hello");
  });

  it("forgets a draft when it is emptied", () => {
    const s = memory();
    const d = createDrafts(s);
    d.set("a", "x");
    d.set("a", "");
    expect(s.data.size).toBe(0);
    expect(d.text("a")).toBe("");
  });

  it("drops drafts untouched for 30 days when it loads", () => {
    const s = memory({
      "cm.draft.old": JSON.stringify({ text: "old", at: 0 }),
      "cm.draft.new": JSON.stringify({ text: "new", at: 31 * DAY }),
      "other.key": "kept",
    });
    const d = createDrafts(s, () => 31 * DAY);
    expect(d.text("old")).toBe("");
    expect(d.text("new")).toBe("new");
    expect(s.data.get("other.key")).toBe("kept");
  });

  it("returns unsent prompts before what the box holds", () => {
    const d = createDrafts(memory());
    d.set("a", "typed since");
    d.returnToBox("a", ["first", "second"]);
    expect(d.text("a")).toBe("first\n\nsecond\n\ntyped since");
  });

  it("returns a prompt into an empty box as it was", () => {
    const d = createDrafts(memory());
    d.returnToBox("a", ["only"]);
    expect(d.text("a")).toBe("only");
    d.returnToBox("a", ["  "]);
    expect(d.text("a")).toBe("only");
  });

  it("moves a draft only into an empty box", () => {
    const d = createDrafts(memory());
    d.set("new:/w", "carried");
    expect(d.move("new:/w", "s1")).toBe(true);
    expect(d.text("s1")).toBe("carried");
    expect(d.text("new:/w")).toBe("");
    d.set("new:/w", "second");
    expect(d.move("new:/w", "s1")).toBe(false);
    expect(d.text("new:/w")).toBe("second");
  });

  it("tells a box's listeners when its text changes, and no one else", () => {
    const d = createDrafts(memory());
    const a = vi.fn();
    const b = vi.fn();
    d.subscribe("a", a);
    d.subscribe("b", b);
    d.set("a", "x");
    d.set("a", "x");
    expect(a).toHaveBeenCalledTimes(1);
    expect(b).not.toHaveBeenCalled();
  });

  it("hands a caret back once", () => {
    const d = createDrafts(null);
    d.rememberCaret("a", { start: 1, end: 2, focused: true });
    expect(d.takeCaret("a")).toEqual({ start: 1, end: 2, focused: true });
    expect(d.takeCaret("a")).toBeNull();
  });

  it("reads a draft again when another window wrote it", () => {
    const s = memory();
    const here = createDrafts(s);
    const there = createDrafts(s);
    expect(here.text("x")).toBe("");
    const redraw = vi.fn();
    here.subscribe("x", redraw);
    there.set("x", "from the other window");
    here.changedElsewhere("cm.draft.x");
    expect(redraw).toHaveBeenCalled();
    expect(here.text("x")).toBe("from the other window");
    here.changedElsewhere("other.key");
    expect(redraw).toHaveBeenCalledTimes(1);
  });

  it("keeps working without storage", () => {
    const d = createDrafts(null);
    d.set("a", "x");
    expect(d.text("a")).toBe("x");
  });
});
