import { describe, expect, it } from "vitest";
import type { Question } from "./chat";
import {
  ARRIVAL_DWELL_MS,
  answering,
  boxEdited,
  earlyDraftLine,
  initialCard,
  keysLine,
  sendFailure,
  stepCard,
  waitingLine,
  type CardInput,
  type CardRequest,
  type CardState,
} from "./requestCard";

const opts = (...labels: string[]) => labels.map((label) => ({ label, description: "" }));
const color: Question = { question: "Which color?", header: "Color", options: opts("Red", "Green", "Blue"), multiSelect: false };
const size: Question = { question: "Which size?", header: "Size", options: opts("Small", "Large"), multiSelect: false };
const fruit: Question = { question: "Which fruits?", header: "Fruit", options: opts("First", "Second", "Third"), multiSelect: true };

const ask = (...questions: Question[]): CardRequest => ({ kind: "question", requestId: "r1", questions });
const perm = (m: { defaultToNo?: boolean; requiresUserInteraction?: boolean } = {}): CardRequest => ({ kind: "permission", requestId: "p1", ...m });

const SHOWN = 1000;
const READY = SHOWN + ARRIVAL_DWELL_MS;
const card = (r: CardRequest, box = "") => initialCard(r, box, SHOWN);

const key = (k: "ArrowUp" | "ArrowDown" | "ArrowLeft" | "ArrowRight" | "Enter" | " ", at = READY): CardInput => ({ kind: "key", key: k, at });
const box = (text: string, confirming = false, at = READY): CardInput => ({ kind: "box", text, confirming, at });
/** A number on the focused card. */
const digit = (n: number, at = READY): CardInput => ({ kind: "digit", n, at });
const click = (row: number, at = READY): CardInput => ({ kind: "click", row, at });

/** Runs inputs in order and returns the last step. */
function run(r: CardRequest, s: CardState, ...inputs: CardInput[]) {
  let step = stepCard(r, s, inputs[0]);
  for (const input of inputs.slice(1)) step = stepCard(r, step.state, input);
  return step;
}

describe("initialCard", () => {
  it("starts a question on its first option, a permission on Allow", () => {
    expect(card(ask(color)).hi).toBe(0);
    expect(card(perm()).hi).toBe(0);
    expect(card(ask(color)).shownAt).toBe(SHOWN);
  });

  it("starts on Deny when Claude marks the permission", () => {
    expect(card(perm({ defaultToNo: true })).hi).toBe(1);
    expect(card(perm({ requiresUserInteraction: true })).hi).toBe(1);
  });

  it("marks an early draft only when the box holds text", () => {
    expect(card(ask(color), "half a thought").earlyDraft).toBe(true);
    expect(card(ask(color), "  \n").earlyDraft).toBe(false);
  });

  it("keeps a tick list per part", () => expect(card(ask(fruit, color)).picked).toEqual([[], []]));
});

describe("stepCard on a question", () => {
  it("moves the highlight with the arrows, ↓ past the last option to the own-answer row, and stops at the ends", () => {
    const r = ask(color);
    expect(run(r, card(r), key("ArrowUp")).state.hi).toBe(0);
    expect(run(r, card(r), key("ArrowDown"), key("ArrowDown"), key("ArrowDown")).state.hi).toBe(3);
    expect(run(r, card(r), key("ArrowDown"), key("ArrowDown"), key("ArrowDown"), key("ArrowDown")).state.hi).toBe(3);
  });

  it("does nothing on Enter on the own-answer row while the part has no own answer", () => {
    const r = ask(color);
    const own = run(r, card(r), key("ArrowDown"), key("ArrowDown"), key("ArrowDown")).state;
    const step = stepCard(r, own, key("Enter"));
    expect(step.handled).toBe(true);
    expect(step.outcome).toBeUndefined();
    expect(step.state).toBe(own);
    expect(stepCard(r, own, click(3)).outcome).toBeUndefined();
  });

  it("takes the highlighted option on Enter", () => {
    const r = ask(color);
    const step = run(r, card(r), key("ArrowDown"), key("Enter"));
    expect(step.outcome).toEqual({ kind: "answer", answers: { "Which color?": "Green" } });
    expect(step.state.sending).toBe(true);
  });

  it("answers with a number alone in the box as text, never as the option it names", () => {
    const r = ask(color);
    const step = stepCard(r, card(r), box(" 3 "));
    expect(step.outcome).toEqual({ kind: "answer", answers: { "Which color?": "3" } });
    expect(step.state.hi).toBe(0);
  });

  it("answers with a number naming no row as text", () => {
    const r = ask(color);
    expect(stepCard(r, card(r), box("7")).outcome).toEqual({ kind: "answer", answers: { "Which color?": "7" } });
  });

  it("answers with an own answer, digits first included", () => {
    const r = ask(color);
    expect(stepCard(r, card(r), box("3 cups")).outcome).toEqual({ kind: "answer", answers: { "Which color?": "3 cups" } });
    expect(stepCard(r, card(r), box("/model opus")).outcome).toEqual({ kind: "answer", answers: { "Which color?": "/model opus" } });
  });

  it("chooses at once with a digit, and takes one naming no row doing nothing", () => {
    const r = ask(color);
    expect(stepCard(r, card(r), digit(2)).outcome).toEqual({ kind: "answer", answers: { "Which color?": "Green" } });
    const s = card(r);
    const none = stepCard(r, s, digit(9));
    expect(none.handled).toBe(true);
    expect(none.outcome).toBeUndefined();
    expect(none.state).toBe(s);
  });

  it("answers on a click", () => {
    const r = ask(color);
    expect(stepCard(r, card(r), click(2)).outcome).toEqual({ kind: "answer", answers: { "Which color?": "Blue" } });
  });

  it("swallows Space outside a multi-select", () => {
    const r = ask(color);
    const step = stepCard(r, card(r), key(" "));
    expect(step.handled).toBe(true);
    expect(step.state.picked).toEqual([[]]);
  });

  it("leaves ← and → to the box with one part", () => {
    const r = ask(color);
    expect(stepCard(r, card(r), key("ArrowLeft")).handled).toBe(false);
    expect(stepCard(r, card(r), key("ArrowRight")).handled).toBe(false);
  });
});

describe("stepCard on a multi-select", () => {
  const r = ask(fruit);

  it("ticks with Space and sends the ticks in option order", () => {
    const step = run(r, card(r), key("ArrowDown"), key("ArrowDown"), key(" "), key("ArrowUp"), key("ArrowUp"), key(" "), key("Enter"));
    expect(step.outcome).toEqual({ kind: "answer", answers: { "Which fruits?": "First, Third" } });
  });

  it("takes the highlighted option with nothing ticked", () => {
    expect(run(r, card(r), key("ArrowDown"), key("Enter")).outcome).toEqual({ kind: "answer", answers: { "Which fruits?": "Second" } });
  });

  it("answers with a number alone in the box as text, ticking nothing", () => {
    const step = stepCard(r, card(r), box("3"));
    expect(step.outcome).toEqual({ kind: "answer", answers: { "Which fruits?": "3" } });
    expect(step.state.picked).toEqual([[]]);
  });

  it("ticks with a click and a digit on the focused card", () => {
    expect(stepCard(r, card(r), click(1)).state.picked).toEqual([[1]]);
    expect(stepCard(r, card(r), digit(3)).state.picked).toEqual([[2]]);
  });

  it("joins an own answer to the ticks", () => {
    const ticked = stepCard(r, card(r), key(" ")).state;
    expect(stepCard(r, ticked, box("a kiwi")).outcome).toEqual({ kind: "answer", answers: { "Which fruits?": "First, a kiwi" } });
  });
});

describe("a digit (a number on the focused card)", () => {
  it("chooses a single-select question's option at once, as Enter on it would", () => {
    const r = ask(color);
    const step = stepCard(r, card(r), digit(2));
    expect(step.handled).toBe(true);
    expect(step.outcome).toEqual({ kind: "answer", answers: { "Which color?": "Green" } });
    expect(step.clearBox).toBeUndefined();
  });

  it("moves on to the next part, and the last part's number sends them all", () => {
    const r = ask(color, size);
    const first = stepCard(r, card(r), digit(2));
    expect(first.outcome).toBeUndefined();
    expect(first.state.part).toBe(1);
    expect(stepCard(r, first.state, digit(1)).outcome).toEqual({ kind: "answer", answers: { "Which color?": "Green", "Which size?": "Small" } });
  });

  it("ticks and unticks in a multi-select, sending nothing", () => {
    const r = ask(fruit);
    const ticked = stepCard(r, card(r), digit(3));
    expect(ticked.outcome).toBeUndefined();
    expect(ticked.state.picked).toEqual([[2]]);
    expect(stepCard(r, ticked.state, digit(3)).state.picked).toEqual([[]]);
  });

  it("allows on 1 and denies on 2 over a permission", () => {
    expect(stepCard(perm(), card(perm()), digit(1)).outcome).toEqual({ kind: "allow" });
    expect(stepCard(perm(), card(perm()), digit(2)).outcome).toEqual({ kind: "deny", reason: null });
  });

  it("picks from the own-answer row too", () => {
    const r = ask(color);
    const own = run(r, card(r), key("ArrowDown"), key("ArrowDown"), key("ArrowDown")).state;
    expect(stepCard(r, own, digit(1)).outcome).toEqual({ kind: "answer", answers: { "Which color?": "Red" } });
  });

  it("does nothing, and is still taken, when it names no option", () => {
    const s = card(ask(size));
    const q = stepCard(ask(size), s, digit(3));
    expect(q.handled).toBe(true);
    expect(q.outcome).toBeUndefined();
    expect(q.state).toBe(s);
    const p = stepCard(perm(), card(perm()), digit(3));
    expect(p.handled).toBe(true);
    expect(p.outcome).toBeUndefined();
  });

  it("waits while an answer is on its way", () => {
    const r = ask(color);
    const sent = stepCard(r, card(r), key("Enter")).state;
    for (const n of [2, 9]) {
      const step = stepCard(r, sent, digit(n));
      expect(step.handled).toBe(true);
      expect(step.outcome).toBeUndefined();
    }
  });
});

describe("stepCard across parts", () => {
  const r = ask(color, size);

  it("moves to the next part on a choice and sends both with the last", () => {
    const first = stepCard(r, card(r), key("Enter"));
    expect(first.outcome).toBeUndefined();
    expect(first.state.part).toBe(1);
    expect(first.state.hi).toBe(0);
    const last = stepCard(r, first.state, digit(2));
    expect(last.outcome).toEqual({ kind: "answer", answers: { "Which color?": "Red", "Which size?": "Large" } });
  });

  it("keeps each part's choice across ← and →", () => {
    const s = run(r, card(r), key("ArrowDown"), key("Enter"), key("ArrowLeft")).state;
    expect(s.part).toBe(0);
    expect(s.hi).toBe(1);
    expect(s.answers).toEqual({ "Which color?": "Green" });
    const back = stepCard(r, s, key("ArrowRight")).state;
    expect(back.part).toBe(1);
    expect(back.hi).toBe(0);
    expect(stepCard(r, back, key("ArrowRight")).state.part).toBe(1);
    expect(stepCard(r, s, key("ArrowLeft")).state.part).toBe(0);
  });

  it("keeps an own answer for an earlier part, empties the box, and comes back to its row", () => {
    const first = stepCard(r, card(r), box("teal"));
    expect(first.outcome).toBeUndefined();
    expect(first.clearBox).toBe(true);
    expect(first.state.part).toBe(1);
    expect(first.state.typed).toEqual({ 0: "teal" });
    expect(first.state.answers).toEqual({ "Which color?": "teal" });
    const back = stepCard(r, first.state, key("ArrowLeft")).state;
    expect(back.hi).toBe(color.options.length);
    // Enter on the own-answer row with an empty box takes the kept text.
    expect(stepCard(r, back, key("Enter")).state.answers).toEqual({ "Which color?": "teal" });
    const last = stepCard(r, first.state, box("huge"));
    expect(last.outcome).toEqual({ kind: "answer", answers: { "Which color?": "teal", "Which size?": "huge" } });
    expect(last.state.typed).toEqual({ 0: "teal" });
  });

  it("reaches the own-answer row by ↓ whether or not it holds an answer", () => {
    expect(run(r, card(r), key("ArrowDown"), key("ArrowDown"), key("ArrowDown")).state.hi).toBe(3);
    const back = run(r, card(r), box("teal"), key("ArrowLeft")).state;
    expect(stepCard(r, { ...back, hi: 2 }, key("ArrowDown")).state.hi).toBe(3);
  });

  it("drops a part's own answer when an option is chosen for it", () => {
    const back = run(r, card(r), box("teal"), key("ArrowLeft"), key("ArrowUp")).state;
    const chosen = stepCard(r, back, key("Enter")).state;
    expect(chosen.typed).toEqual({});
    expect(chosen.answers).toEqual({ "Which color?": "Blue" });
  });

  it("keeps each part's ticks", () => {
    const m = ask(fruit, color);
    const s = run(m, card(m), key(" "), key("ArrowRight"), key("ArrowLeft")).state;
    expect(s.picked).toEqual([[0], []]);
  });
});

describe("stepCard on a permission", () => {
  it("allows on Enter, denies on ↓ then Enter", () => {
    const r = perm();
    expect(stepCard(r, card(r), key("Enter")).outcome).toEqual({ kind: "allow" });
    expect(run(r, card(r), key("ArrowDown"), key("Enter")).outcome).toEqual({ kind: "deny", reason: null });
  });

  it("denies with a number alone in the box as the user's words, never taking the row it names", () => {
    const r = perm();
    for (const n of ["1", "2", "3"]) expect(stepCard(r, card(r), box(n)).outcome).toEqual({ kind: "deny", reason: n });
  });

  it("denies with the user's words", () => {
    const r = perm();
    expect(stepCard(r, card(r), box(" 1. use a temp dir\n")).outcome).toEqual({ kind: "deny", reason: "1. use a temp dir" });
  });

  it("allows on 1 and denies on 2 at once with a digit, whatever the highlight", () => {
    const r = perm();
    expect(stepCard(r, card(r), digit(1)).outcome).toEqual({ kind: "allow" });
    expect(run(r, card(r), key("ArrowDown"), digit(1)).outcome).toEqual({ kind: "allow" });
    expect(stepCard(r, card(r), digit(2)).outcome).toEqual({ kind: "deny", reason: null });
    const five = stepCard(r, card(r), digit(5));
    expect(five.handled).toBe(true);
    expect(five.outcome).toBeUndefined();
  });

  it("answers a click on either row", () => {
    const r = perm({ defaultToNo: true });
    expect(stepCard(r, card(r), click(0)).outcome).toEqual({ kind: "allow" });
    expect(stepCard(r, card(r), click(1)).outcome).toEqual({ kind: "deny", reason: null });
  });

  it("swallows Space and leaves ← → alone", () => {
    const r = perm();
    expect(stepCard(r, card(r), key(" ")).handled).toBe(true);
    expect(stepCard(r, card(r), key("ArrowLeft")).handled).toBe(false);
  });

  for (const marks of [{ defaultToNo: true }, { requiresUserInteraction: true }]) {
    describe(`starting on Deny (${Object.keys(marks)[0]})`, () => {
      const r = perm(marks);

      it("denies on Enter and on 2, allows on ↑ then Enter", () => {
        expect(stepCard(r, card(r), key("Enter")).outcome).toEqual({ kind: "deny", reason: null });
        expect(stepCard(r, card(r), digit(2)).outcome).toEqual({ kind: "deny", reason: null });
        expect(run(r, card(r), key("ArrowUp"), key("Enter")).outcome).toEqual({ kind: "allow" });
      });

      it("denies with a 1 typed in the box as the user's words, the highlight left on Deny", () => {
        const step = stepCard(r, card(r), box("1"));
        expect(step.outcome).toEqual({ kind: "deny", reason: "1" });
        expect(step.refusal).toBeUndefined();
        expect(step.state.hi).toBe(1);
      });

      it("refuses a digit 1", () => {
        const step = stepCard(r, card(r), digit(1));
        expect(step.state.hi).toBe(1);
        expect(step.refusal).toBe("Choose Allow with ↑ and Enter");
        expect(step.handled).toBe(true);
      });
    });
  }
});

describe("arrival", () => {
  const sending: [string, CardRequest, CardInput][] = [];
  for (const at of [SHOWN - 40, READY - 1]) {
    sending.push(
      [`Enter at ${at}`, perm(), key("Enter", at)],
      [`a number in the box at ${at}`, perm(), box("2", false, at)],
      [`an own answer at ${at}`, ask(color), box("teal", false, at)],
      [`a click at ${at}`, perm(), click(0, at)],
      [`a digit over a question at ${at}`, ask(color), digit(1, at)],
      [`a digit over a permission at ${at}`, perm(), digit(1, at)],
    );
  }

  for (const [name, r, input] of sending) {
    it(`ignores ${name}`, () => {
      const s = card(r);
      const step = stepCard(r, s, input);
      expect(step.handled).toBe(true);
      expect(step.outcome).toBeUndefined();
      expect(step.refusal).toBeUndefined();
      expect(step.clearBox).toBeUndefined();
      expect(step.state).toBe(s);
    });
  }

  it("still moves and ticks", () => {
    const m = ask(fruit);
    const s = run(m, card(m), key("ArrowDown", SHOWN), key(" ", SHOWN)).state;
    expect(s.hi).toBe(1);
    expect(s.picked).toEqual([[1]]);
  });

  it("takes a digit naming no option, doing nothing", () => {
    expect(stepCard(ask(color), card(ask(color)), digit(9, SHOWN)).handled).toBe(true);
  });

  it("acts from shownAt + ARRIVAL_DWELL_MS", () => {
    expect(stepCard(perm(), card(perm()), key("Enter", READY)).outcome).toEqual({ kind: "allow" });
    expect(stepCard(ask(color), card(ask(color)), click(0, READY)).outcome).toBeDefined();
  });
});

describe("sending", () => {
  it("ignores every input until it fails", () => {
    const r = perm();
    const sent = stepCard(r, card(r), key("Enter")).state;
    for (const input of [key("Enter"), key("ArrowDown"), box("2"), click(1), digit(2)]) {
      const step = stepCard(r, sent, input);
      expect(step.handled).toBe(true);
      expect(step.outcome).toBeUndefined();
      expect(step.state).toBe(sent);
    }
    const failed = stepCard(r, sent, { kind: "failed" }).state;
    expect(failed.sending).toBe(false);
    expect(stepCard(r, failed, key("Enter")).outcome).toEqual({ kind: "allow" });
  });
});

describe("an early draft", () => {
  it("refuses its first Enter with the line and answers when confirming", () => {
    const r = ask(color);
    const s = card(r, "draft");
    const first = stepCard(r, s, box("draft"));
    expect(first.outcome).toBeUndefined();
    expect(first.refusal).toBe(earlyDraftLine(r));
    expect(first.state.sending).toBe(false);
    expect(stepCard(r, first.state, box("draft", true)).outcome).toEqual({ kind: "answer", answers: { "Which color?": "draft" } });
  });

  it("leaves choosing on the card alone", () => {
    const r = perm();
    expect(stepCard(r, card(r, "draft"), digit(2)).outcome).toEqual({ kind: "deny", reason: null });
    expect(run(r, card(r, "draft"), key("ArrowDown"), key("Enter")).outcome).toEqual({ kind: "deny", reason: null });
  });

  it("clears once the box is emptied", () => {
    const r = ask(color);
    const s = card(r, "draft");
    expect(boxEdited(s, "draft more").earlyDraft).toBe(true);
    const emptied = boxEdited(s, " ");
    expect(emptied.earlyDraft).toBe(false);
    expect(stepCard(r, boxEdited(emptied, "new"), box("new")).outcome).toBeDefined();
    expect(boxEdited(emptied, "")).toBe(emptied);
  });
});

describe("the lines", () => {
  it("words the early draft and ⌃Enter by kind", () => {
    expect(earlyDraftLine(ask(color))).toBe(
      "Claude asked while you were typing. Enter again answers with your text, or Shift+Tab to choose on the card and keep it.",
    );
    expect(earlyDraftLine(perm())).toBe(
      "Claude asked for permission while you were typing. Enter again denies the call with your text, or Shift+Tab to choose on the card and keep it.",
    );
    expect(waitingLine(ask(color))).toBe("Claude is waiting for your answer: Enter answers with your text, Esc stops the reply.");
    expect(waitingLine(perm())).toBe("Claude is waiting for your answer: Enter denies the call with your text, Esc stops the reply.");
  });

  it("says a request Claude stopped waiting on without its id, and anything else plainly", () => {
    expect(sendFailure("claude is not waiting on request x")).toEqual({
      text: "Your answer wasn't sent: Claude is no longer waiting for it. It's still in the box.",
    });
    expect(sendFailure("broken pipe (os error 32)")).toEqual({
      text: "Your answer wasn't sent. It's still in the box.",
      title: "broken pipe (os error 32)",
    });
  });
});

describe("answering", () => {
  it("labels the button by what Enter would do", () => {
    const q = ask(color);
    expect(answering(q, card(q), "")).toEqual({ label: "Answer", placeholder: "Type your own answer…", ready: false });
    expect(answering(q, card(q), "2")).toMatchObject({ label: "Answer", ready: true });
    expect(answering(q, card(q), "7")).toMatchObject({ label: "Answer", ready: true });
    expect(answering(q, card(q), "teal")).toMatchObject({ label: "Answer", ready: true });
    const p = perm();
    expect(answering(p, card(p), "")).toEqual({ label: "Deny", placeholder: "Or say what Claude should do instead…", ready: false });
    for (const t of ["1", "2", "3", "use a temp dir"]) expect(answering(p, card(p), t)).toMatchObject({ label: "Deny", ready: true });
    const strict = perm({ defaultToNo: true });
    expect(answering(strict, card(strict), "1")).toMatchObject({ label: "Deny", ready: true });
  });

  it("is ready with ticks in a multi-select and an empty box", () => {
    const m = ask(fruit);
    expect(answering(m, stepCard(m, card(m), key(" ")).state, "")).toMatchObject({ label: "Answer", ready: true });
  });
});

describe("keysLine", () => {
  it("words each kind, pointing to the focused card for numbers", () => {
    const q = ask(color);
    expect(keysLine(q, card(q), "", false)).toBe("↑ / ↓ and Enter to choose · Shift+Tab to the card for numbers · Esc to stop the reply");
    const m = ask(fruit);
    expect(keysLine(m, card(m), "", false)).toBe(
      "↑ / ↓ and Space to tick, then Enter · type to add your own · Shift+Tab to the card for numbers · Esc to stop the reply",
    );
    const two = ask(color, fruit);
    expect(keysLine(two, card(two), "", false)).toBe(
      "← / → for other questions · ↑ / ↓ and Enter to choose · Shift+Tab to the card for numbers · Esc to stop the reply",
    );
    expect(keysLine(perm(), card(perm()), "", false)).toBe("Enter to allow · ↓ then Enter to deny · Shift+Tab to the card for numbers · Esc to stop the reply");
    const strict = perm({ requiresUserInteraction: true });
    expect(keysLine(strict, card(strict), "", false)).toBe("Enter to deny · ↑ then Enter to allow · Esc to stop the reply");
  });

  it("says what Enter does with the box's text, a number alone included", () => {
    const q = ask(color);
    for (const t of ["2", "teal"]) expect(keysLine(q, card(q), t, false)).toBe("Enter answers with your text");
    for (const t of ["1", "2", "no"]) expect(keysLine(perm(), card(perm()), t, false)).toBe("Enter denies with your text");
    const strict = perm({ defaultToNo: true });
    expect(keysLine(strict, card(strict), "1", false)).toBe("Enter denies with your text");
  });

  it("names the card's numbers and the way back when the card is focused, whatever the box holds", () => {
    const back = " · Esc to stop the reply · Tab to go back to the box";
    expect(keysLine(perm(), card(perm()), "draft", true)).toBe(`Enter or 1 to allow · ↓ then Enter, or 2, to deny${back}`);
    const strict = perm({ defaultToNo: true });
    expect(keysLine(strict, card(strict), "", true)).toBe(`Enter or 2 to deny · ↑ then Enter to allow${back}`);
    const q = ask(color);
    expect(keysLine(q, card(q), "", true)).toBe(`↑ / ↓ and Enter, or a number, to choose${back}`);
    const two = ask(fruit, color);
    expect(keysLine(two, card(two), "", true)).toBe(
      `← / → for other questions · ↑ / ↓ and Space, or a number, to tick, then Enter · type to add your own${back}`,
    );
  });
});
