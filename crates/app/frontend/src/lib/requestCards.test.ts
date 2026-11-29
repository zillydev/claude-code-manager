import { describe, expect, it } from "vitest";
import type { DraftStorage } from "./drafts";
import { initialCard } from "./requestCard";
import { createRequestCards } from "./requestCards";

function memory(): DraftStorage & { data: Map<string, string> } {
  const data = new Map<string, string>();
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

const ask = { kind: "question" as const, requestId: "r1", questions: [{ question: "Q?", header: "", options: [{ label: "A", description: "" }], multiSelect: false }] };

describe("requestCards", () => {
  it("keeps a card across a reload, without this window's showing of it", () => {
    const s = memory();
    const cards = createRequestCards(s, () => {}, () => 5);
    cards.set("s1", { ...initialCard(ask, "", 100), part: 0, hi: 1, typed: { 0: "mine" }, sending: true });
    const raw = JSON.parse(s.data.get("cm.draft.request.r1")!);
    expect(raw).toMatchObject({ hi: 1, typed: { 0: "mine" }, at: 5, sessionId: "s1" });
    expect(raw).not.toHaveProperty("shownAt");
    expect(raw).not.toHaveProperty("sending");
    const back = createRequestCards(s, () => {}).get("r1")!;
    expect(back).toMatchObject({ hi: 1, sending: false, shownAt: Infinity });
  });

  it("notifies the card's readers", () => {
    const cards = createRequestCards(memory(), () => {});
    let n = 0;
    cards.subscribe("r1", () => n++);
    const s = initialCard(ask, "", 0);
    cards.set("s1", s);
    cards.set("s1", s);
    expect(n).toBe(1);
  });

  it("puts own answers never sent back in the box when the request leaves unanswered, and drops the card", () => {
    const s = memory();
    const back: [string, string[]][] = [];
    const cards = createRequestCards(s, (id, t) => void back.push([id, t]));
    cards.set("s1", { ...initialCard(ask, "", 0), typed: { 0: "two cups" } });
    cards.left("s1", "r1", false);
    expect(back).toEqual([["s1", ["two cups"]]]);
    expect(cards.get("r1")).toBeUndefined();
    expect(s.data.size).toBe(0);
  });

  it("keeps them out of the box once the answer carrying them went out", () => {
    const back: string[][] = [];
    const cards = createRequestCards(memory(), (_, t) => void back.push(t));
    cards.set("s1", { ...initialCard(ask, "", 0), typed: { 0: "two cups" } });
    cards.left("s1", "r1", true);
    expect(back).toEqual([]);
    expect(cards.get("r1")).toBeUndefined();
  });

  it("sweeps the cards this window kept for a session whose requests ended while no page held them", async () => {
    const s = memory();
    const before: [string, string[]][] = [];
    const mine = createRequestCards(s, () => {}, () => 5, () => "main");
    mine.set("s1", { ...initialCard(ask, "", 0), typed: { 0: "green tea" } });
    mine.set("s1", { ...initialCard({ ...ask, requestId: "up" }, "", 0) });
    mine.set("s2", { ...initialCard({ ...ask, requestId: "other-session" }, "", 0), typed: { 0: "x" } });
    createRequestCards(s, () => {}, () => 5, () => "second").set("s1", { ...initialCard({ ...ask, requestId: "other-window" }, "", 0), typed: { 0: "y" } });
    // A reload: nothing in memory, the host gone.
    const open = Promise.resolve(new Set(["main", "second"]));
    const back = createRequestCards(s, (id, t) => void before.push([id, t]), () => 6, () => "main", () => open);
    back.sweep("s1", new Set(["up"]));
    await open;
    expect(before).toEqual([["s1", ["green tea"]]]);
    expect([...s.data.keys()].sort()).toEqual(["cm.draft.request.other-session", "cm.draft.request.other-window", "cm.draft.request.up"]);
  });

  it("sweeps a closed window's cards for the session, and leaves an open window's to it", async () => {
    const s = memory();
    const card = (requestId: string, typed: string) => ({ ...initialCard({ ...ask, requestId }, "", 0), typed: { 0: typed } });
    createRequestCards(s, () => {}, () => 5, () => "win-1").set("s1", card("closed", "green tea"));
    createRequestCards(s, () => {}, () => 5, () => "win-2").set("s1", card("open", "oolong"));
    const back: [string, string[]][] = [];
    const open = Promise.resolve(new Set(["main", "win-2"]));
    const main = createRequestCards(s, (id, t) => void back.push([id, t]), () => 6, () => "main", () => open);
    main.sweep("s1", new Set());
    await open;
    expect(back).toEqual([["s1", ["green tea"]]]);
    expect([...s.data.keys()]).toEqual(["cm.draft.request.open"]);
  });

  it("leaves every card this window drew when its close is confirmed, and another window's to it", () => {
    const s = memory();
    createRequestCards(s, () => {}, () => 5, () => "main").set("s1", { ...initialCard({ ...ask, requestId: "main's" }, "", 0), typed: { 0: "x" } });
    const back: [string, string[]][] = [];
    const win = createRequestCards(s, (id, t) => void back.push([id, t]), () => 5, () => "win-1");
    win.set("s1", { ...initialCard(ask, "", 0), typed: { 0: "green tea" } });
    win.set("s2", { ...initialCard({ ...ask, requestId: "r2" }, "", 0), typed: { 0: "oolong" } });
    win.closing();
    expect(back.sort()).toEqual([["s1", ["green tea"]], ["s2", ["oolong"]]]);
    expect([...s.data.keys()]).toEqual(["cm.draft.request.main's"]);
  });
});
