// Where a question or permission card is, and what each key, click or box answer does to it. Pure.

import type { Question } from "./chat";

/** The fields of a `ChatRequest` the card reads. */
export type CardRequest =
  | { kind: "question"; requestId: string; questions: Question[] }
  | { kind: "permission"; requestId: string; defaultToNo?: boolean; requiresUserInteraction?: boolean };

export interface CardState {
  requestId: string;
  /** The question on screen; 0 for a permission. */
  part: number;
  /** The highlighted row: an option, a question's own-answer row (`options.length`), or a permission's Allow (0) and Deny (1). */
  hi: number;
  /** Per part, the ticked options of a multi-select. */
  picked: number[][];
  /** Per question text, the parts answered so far. */
  answers: Record<string, string>;
  /** Per part, an own answer given for a part the card has moved past (its text no longer in the box). */
  typed: Record<number, string>;
  /** `performance.now()` when the card was last shown in this window. */
  shownAt: number;
  /** The box held text when the card was shown, and has not been empty since. */
  earlyDraft: boolean;
  /** An outcome is on its way; input waits for it. */
  sending: boolean;
}

export type CardInput =
  | ({ at: number } & (
      | { kind: "key"; key: "ArrowUp" | "ArrowDown" | "ArrowLeft" | "ArrowRight" | "Enter" | " " }
      /** A number on the focused card. */
      | { kind: "digit"; n: number }
      | { kind: "box"; text: string; confirming: boolean }
      | { kind: "click"; row: number }
    ))
  | { kind: "failed" };

export const ARRIVAL_DWELL_MS = 500;

export type CardOutcome =
  | { kind: "answer"; answers: Record<string, string> }
  | { kind: "allow" }
  | { kind: "deny"; reason: string | null };

export interface CardStep {
  state: CardState;
  outcome?: CardOutcome;
  refusal?: string;
  /** The box's text went into the card (an own answer for a part before the last). */
  clearBox?: true;
  /** The input was used, so the key's default should not run. */
  handled: boolean;
}

const ALLOW = 0;
const DENY = 1;
const REFUSE_ALLOW = "Choose Allow with ↑ and Enter";

const startsOnDeny = (r: CardRequest) => r.kind === "permission" && !!(r.defaultToNo || r.requiresUserInteraction);

export function initialCard(request: CardRequest, boxText: string, now: number): CardState {
  return {
    requestId: request.requestId,
    part: 0,
    hi: startsOnDeny(request) ? DENY : 0,
    picked: request.kind === "question" ? request.questions.map(() => []) : [],
    answers: {},
    typed: {},
    shownAt: now,
    earlyDraft: boxText.trim() !== "",
    sending: false,
  };
}

/** The box's text changed: emptying it ends an early draft. */
export function boxEdited(s: CardState, text: string): CardState {
  return s.earlyDraft && text.trim() === "" ? { ...s, earlyDraft: false } : s;
}

const toggle = (picked: number[], i: number) => (picked.includes(i) ? picked.filter((p) => p !== i) : [...picked, i].sort((a, b) => a - b));

const withTicks = (s: CardState, part: number, ticks: number[]): number[][] => s.picked.map((p, i) => (i === part ? ticks : p));

/** Where the highlight lands on arriving at a part: its own answer, its chosen option, or the first. */
function arriveHi(question: Question, s: CardState, part: number): number {
  if (s.typed[part] !== undefined) return question.options.length;
  const chosen = question.options.findIndex((o) => o.label === s.answers[question.question]);
  return chosen >= 0 && !question.multiSelect ? chosen : 0;
}

/** Records a part's answer, then moves to the next part or, on the last, sends them all. */
function answerPart(questions: Question[], s: CardState, value: string, typed: string | null): CardStep {
  const question = questions[s.part];
  const answers = { ...s.answers, [question.question]: value };
  const own = { ...s.typed };
  delete own[s.part];
  const last = s.part + 1 >= questions.length;
  if (typed !== null && !last) own[s.part] = typed;
  const next = { ...s, answers, typed: own };
  if (last) return { state: { ...next, sending: true }, outcome: { kind: "answer", answers }, handled: true };
  const part = s.part + 1;
  return { state: { ...next, part, hi: arriveHi(questions[part], next, part) }, handled: true };
}

function multiValue(question: Question, ticks: number[], text: string | undefined): string {
  const labels = ticks.map((i) => question.options[i].label);
  if (text) labels.push(text);
  return labels.join(", ");
}

/** Whether a digit names one of the card's rows: a question part's option, or a permission's Allow and Deny. */
function names(request: CardRequest, s: CardState, n: number): boolean {
  return n <= (request.kind === "permission" ? 2 : request.questions[s.part].options.length);
}

const ignored = (s: CardState): CardStep => ({ state: s, handled: true });
const passed = (s: CardState): CardStep => ({ state: s, handled: false });
const send = (s: CardState, outcome: CardOutcome): CardStep => ({ state: { ...s, sending: true }, outcome, handled: true });

/** Takes a question's row: an option chosen or ticked, or the own-answer row's kept text. */
function takeRow(questions: Question[], s: CardState, row: number): CardStep {
  const question = questions[s.part];
  const n = question.options.length;
  if (row >= n) {
    const kept = s.typed[s.part];
    if (kept === undefined) return ignored(s);
    return answerPart(questions, s, question.multiSelect ? multiValue(question, s.picked[s.part], kept) : kept, kept);
  }
  if (question.multiSelect) return { state: { ...s, hi: row, picked: withTicks(s, s.part, toggle(s.picked[s.part], row)) }, handled: true };
  return answerPart(questions, s, question.options[row].label, null);
}

type QuestionRequest = Extract<CardRequest, { kind: "question" }>;

function stepQuestion(request: QuestionRequest, s: CardState, input: Exclude<CardInput, { kind: "failed" }>): CardStep {
  const { questions } = request;
  const question = questions[s.part];
  const n = question.options.length;
  const ticks = s.picked[s.part];
  switch (input.kind) {
    case "click":
      return takeRow(questions, s, input.row);
    case "digit":
      return takeRow(questions, s, input.n - 1);
    case "box": {
      const text = input.text.trim();
      const value = question.multiSelect ? multiValue(question, ticks, text) : text;
      const step = answerPart(questions, s, value, text);
      return step.outcome ? step : { ...step, clearBox: true };
    }
  }
  switch (input.key) {
    case "ArrowUp":
      return { state: { ...s, hi: Math.max(s.hi - 1, 0) }, handled: true };
    case "ArrowDown":
      return { state: { ...s, hi: Math.min(s.hi + 1, n) }, handled: true };
    case "ArrowLeft":
    case "ArrowRight": {
      if (questions.length < 2) return passed(s);
      const part = Math.min(Math.max(s.part + (input.key === "ArrowLeft" ? -1 : 1), 0), questions.length - 1);
      return { state: { ...s, part, hi: arriveHi(questions[part], s, part) }, handled: true };
    }
    case " ":
      if (!question.multiSelect || s.hi >= n) return ignored(s);
      return { state: { ...s, picked: withTicks(s, s.part, toggle(ticks, s.hi)) }, handled: true };
    case "Enter": {
      if (question.multiSelect && ticks.length) return answerPart(questions, s, multiValue(question, ticks, s.typed[s.part]), s.typed[s.part] ?? null);
      if (question.multiSelect && s.hi < n) return answerPart(questions, s, question.options[s.hi].label, null);
      return takeRow(questions, s, s.hi);
    }
  }
}

function stepPermission(request: CardRequest, s: CardState, input: Exclude<CardInput, { kind: "failed" }>): CardStep {
  const deny = (reason: string | null) => send(s, { kind: "deny", reason });
  const take = (row: number) => (row === ALLOW ? send(s, { kind: "allow" }) : deny(null));
  switch (input.kind) {
    case "click":
      return take(input.row);
    case "digit":
      if (input.n === 1 && startsOnDeny(request)) return { state: s, refusal: REFUSE_ALLOW, handled: true };
      return take(input.n - 1);
    case "box":
      return deny(input.text.trim());
  }
  switch (input.key) {
    case "ArrowUp":
      return { state: { ...s, hi: ALLOW }, handled: true };
    case "ArrowDown":
      return { state: { ...s, hi: DENY }, handled: true };
    case " ":
      return ignored(s);
    case "Enter":
      return take(s.hi);
  }
  return passed(s);
}

/** Whether an input would send an outcome, and so waits out the card's arrival. A digit does, as Enter on its row. */
const sends = (input: Exclude<CardInput, { kind: "failed" }>): boolean => input.kind !== "key" || input.key === "Enter";

/** The card's one transition. */
export function stepCard(request: CardRequest, s: CardState, input: CardInput): CardStep {
  if (input.kind === "failed") return { state: { ...s, sending: false }, handled: true };
  if (s.sending) return ignored(s);
  if (input.kind === "digit" && !names(request, s, input.n)) return ignored(s);
  if (sends(input) && input.at < s.shownAt + ARRIVAL_DWELL_MS) return ignored(s);
  if (input.kind === "box") {
    if (input.text.trim() === "") return stepCard(request, s, { kind: "key", key: "Enter", at: input.at });
    if (s.earlyDraft && !input.confirming) return { state: s, refusal: earlyDraftLine(request), handled: true };
  }
  return request.kind === "question" ? stepQuestion(request, s, input) : stepPermission(request, s, input);
}

export function earlyDraftLine(request: CardRequest): string {
  return request.kind === "permission"
    ? "Claude asked for permission while you were typing. Enter again denies the call with your text, or Shift+Tab to choose on the card and keep it."
    : "Claude asked while you were typing. Enter again answers with your text, or Shift+Tab to choose on the card and keep it.";
}

export function waitingLine(request: CardRequest): string {
  return request.kind === "permission"
    ? "Claude is waiting for your answer: Enter denies the call with your text, Esc stops the reply."
    : "Claude is waiting for your answer: Enter answers with your text, Esc stops the reply.";
}

/** A failed `chat_answer` or `chat_dismiss` as the refusal's words; the backend's text is only ever the tooltip. */
export function sendFailure(raw: string): { text: string; title?: string } {
  if (/not waiting on request/i.test(raw)) return { text: "Your answer wasn't sent: Claude is no longer waiting for it. It's still in the box." };
  return { text: "Your answer wasn't sent. It's still in the box.", title: raw };
}

/** The button while a request waits: its label, the box's placeholder, and whether Enter would send. */
export function answering(request: CardRequest, s: CardState, boxText: string): { label: string; placeholder: string; ready: boolean } {
  const empty = boxText.trim() === "";
  if (request.kind === "permission") return { label: "Deny", placeholder: "Or say what Claude should do instead…", ready: !empty };
  const placeholder = "Type your own answer…";
  const ticked = request.questions[s.part].multiSelect && s.picked[s.part].length > 0;
  return { label: "Answer", placeholder, ready: !empty || ticked };
}

/** The keys line under the card: in the box it points to the focused card for numbers, where they pick. */
export function keysLine(request: CardRequest, s: CardState, boxText: string, focused: boolean): string {
  const ESC = "Esc to stop the reply";
  const NUMBERS = "Shift+Tab to the card for numbers";
  const keys = (): string => {
    if (request.kind === "permission") {
      if (startsOnDeny(request)) return `${focused ? "Enter or 2 to deny" : "Enter to deny"} · ↑ then Enter to allow · ${ESC}`;
      return focused ? `Enter or 1 to allow · ↓ then Enter, or 2, to deny · ${ESC}` : `Enter to allow · ↓ then Enter to deny · ${NUMBERS} · ${ESC}`;
    }
    const kind = request.questions[s.part].multiSelect
      ? focused
        ? `↑ / ↓ and Space, or a number, to tick, then Enter · type to add your own · ${ESC}`
        : `↑ / ↓ and Space to tick, then Enter · type to add your own · ${NUMBERS} · ${ESC}`
      : focused
        ? `↑ / ↓ and Enter, or a number, to choose · ${ESC}`
        : `↑ / ↓ and Enter to choose · ${NUMBERS} · ${ESC}`;
    return request.questions.length > 1 ? `← / → for other questions · ${kind}` : kind;
  };
  if (focused) return `${keys()} · Tab to go back to the box`;
  if (boxText.trim() === "") return keys();
  return request.kind === "permission" ? "Enter denies with your text" : "Enter answers with your text";
}
