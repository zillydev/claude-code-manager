import { describe, it, expect } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import QuestionCard, { focusedCardKey } from "./QuestionCard";
import type { ChatRequest, Question } from "../lib/chat";
import { ARRIVAL_DWELL_MS, initialCard, type CardState } from "../lib/requestCard";

const q = (question: string, labels: string[], multiSelect = false): Question => ({
  question,
  header: "Pick",
  multiSelect,
  options: labels.map((label) => ({ label, description: `about ${label}` })),
});

const color = q("Which colour?", ["Red", "Green", "Blue"]);
const size = q("Which size?", ["S", "M"]);
type QuestionRequest = Extract<ChatRequest, { kind: "question" }>;
const ask = (...questions: Question[]): QuestionRequest => ({ kind: "question", requestId: "r", toolUseId: "t", questions });

const draw = (request: QuestionRequest, state: CardState = initialCard(request, "", 100), boxText = "") =>
  renderToStaticMarkup(<QuestionCard request={request} state={state} boxText={boxText} onStep={() => true} />);

const key = (k: string, m: Partial<{ code: string; metaKey: boolean; ctrlKey: boolean; altKey: boolean; shiftKey: boolean }> = {}) => ({
  key: k,
  metaKey: false,
  ctrlKey: false,
  altKey: false,
  shiftKey: false,
  ...m,
});

describe("QuestionCard", () => {
  it("draws the head, the options, the own-answer row and the keys line", () => {
    const html = draw(ask(color));
    expect(html).toContain("data-chat-question");
    expect(html).toContain('data-chat-part="0"');
    expect(html.match(/data-chat-option="true"/g)).toHaveLength(3);
    expect(html).toContain("about Green");
    expect(html).toContain("Or type your own answer in the box below");
    expect(html).toContain("↑ / ↓ and Enter to choose · Shift+Tab to the card for numbers · Esc to stop the reply");
    expect(html.match(/title="Choose \(Enter\)"/g)).toHaveLength(3);
    expect(html).not.toContain("⌥");
    expect(html).toContain(`data-ready-at="${100 + ARRIVAL_DWELL_MS}"`);
    expect(html).not.toContain("1 of");
    expect(html).not.toContain("data-chat-multi");
  });

  it("highlights the own-answer row when ↓ reaches it", () => {
    const r = ask(color);
    const html = draw(r, { ...initialCard(r, "", 100), hi: 3 });
    expect(html).toMatch(/data-chat-own-answer="true" data-active=""/);
    expect(html.match(/data-active=""/g)).toHaveLength(1);
  });

  it("leaves the highlight where it was with a number in the box, or ⌥2's symbol, which Enter answers with", () => {
    for (const text of ["2", "™"]) {
      const html = draw(ask(color), undefined, text);
      expect(html.match(/data-active=""/g)).toHaveLength(1);
      expect(html).toMatch(/data-chat-option="true" data-active=""[^>]*>(?:(?!data-chat-option).)*Red/);
      expect(html).toContain("Enter answers with your text");
    }
  });

  it("shows the part on screen with chevrons, and a part answered in words", () => {
    const r = ask(color, size);
    const s = { ...initialCard(r, "", 0), part: 0, hi: 3, typed: { 0: "Mauve" } };
    const html = draw(r, s);
    expect(html).toContain("1 of 2");
    expect(html).toContain('title="Previous question (←)"');
    expect(html).toContain("Your answer: <span");
    expect(html).toContain("Mauve");
    expect(html).toMatch(/<button type="button" tabindex="-1" title="Choose \(Enter\)" data-chat-own-answer="true" data-active=""/);
    // Tab never lands on a chevron, so its Enter is never taken for the card's.
    expect(html).toMatch(/title="Previous question \(←\)"[^>]*tabindex="-1"/);
    expect(html).toMatch(/title="Next question \(→\)"[^>]*tabindex="-1"/);
    expect(draw(r)).not.toMatch(/<button[^>]*data-chat-own-answer/);
  });

  it("marks a multi-select's ticks", () => {
    const r = ask(q("Which?", ["A", "B", "C"], true));
    const html = draw(r, { ...initialCard(r, "", 0), picked: [[0, 2]] });
    expect(html).toContain("data-chat-multi");
    expect(html).toContain('title="Tick (Space)"');
    expect(html.match(/data-picked=""/g)).toHaveLength(2);
  });

  it("shows the highlighted option's preview under the options", () => {
    const r = ask({ ...color, options: color.options.map((o, i) => ({ ...o, preview: `preview ${i}` })) });
    expect(draw(r)).toContain("preview 0");
    expect(draw(r, { ...initialCard(r, "", 0), hi: 2 })).toContain("preview 2");
    expect(draw(ask(color))).not.toContain("data-chat-preview");
  });

  it("dims the card while its answer is on its way", () => {
    expect(draw(ask(color), { ...initialCard(ask(color), "", 0), sending: true })).toContain("data-sending");
  });

  it("on a focused card, steps on its keys, gives Tab back, leaves ⌥P, ⌥T and ⌥O to the pane, and sends a letter or ⌥ and a number to the box", () => {
    for (const k of ["ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight", "Enter", " ", "1", "9"]) expect(focusedCardKey(key(k))).toBe("step");
    expect(focusedCardKey(key("™", { code: "Digit2", altKey: true }))).toBe("box");
    expect(focusedCardKey(key("ª", { code: "Digit9", altKey: true }))).toBe("box");
    expect(focusedCardKey(key("Tab"))).toBe("tab");
    expect(focusedCardKey(key("Tab", { shiftKey: true }))).toBe("tab");
    for (const code of ["KeyP", "KeyT", "KeyO"]) expect(focusedCardKey(key("π", { code, altKey: true }))).toBe("pane");
    expect(focusedCardKey(key("a"))).toBe("box");
    expect(focusedCardKey(key("A", { shiftKey: true }))).toBe("box");
    expect(focusedCardKey(key("0"))).toBe("box");
    expect(focusedCardKey(key("Escape"))).toBe("pane");
    expect(focusedCardKey(key("c", { ctrlKey: true }))).toBe("pane");
    expect(focusedCardKey(key(".", { metaKey: true }))).toBe("pane");
  });

  it("leaves Enter and Space on a control inside the card to that control", () => {
    expect(focusedCardKey(key("Enter"), true)).toBe("pane");
    expect(focusedCardKey(key(" "), true)).toBe("pane");
    expect(focusedCardKey(key("ArrowDown"), true)).toBe("step");
    expect(focusedCardKey(key("Enter"), false)).toBe("step");
  });
});
