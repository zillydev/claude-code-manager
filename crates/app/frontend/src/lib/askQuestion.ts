/** One rendered line of an AskUserQuestion body. */
export interface AskLine {
  kind: "question" | "option" | "typed" | "preview" | "blank" | "outcome";
  text: string;
  /** For an option row: its label. */
  label?: string;
  /** An option the user picked, or an answer they typed — the renderer accents it. */
  chosen?: boolean;
}

/** One question's answer: the value as written, and its comma-split picks. */
export interface AskAnswer {
  value: string;
  items: string[];
}

interface RawOption {
  label?: unknown;
  description?: unknown;
  /** Shown by Claude Code while the option is highlighted; kept for the pick. */
  preview?: unknown;
}
interface RawQuestion {
  question?: unknown;
  header?: unknown;
  multiSelect?: unknown;
  options?: unknown;
}

const str = (v: unknown): string => (typeof v === "string" ? v : "");

/**
 * AskUserQuestion's input as displayable lines: the question (prefixed with
 * its short header) followed by its options.
 *
 * Returns null when the input isn't the expected shape, so a malformed call
 * falls back to the JSON view rather than rendering an empty card.
 */
export function askLines(
  input: Record<string, unknown>,
  result: string | null = null,
): AskLine[] | null {
  const questions = input.questions;
  if (!Array.isArray(questions) || questions.length === 0) return null;

  const answers = parseAnswers(
    result,
    questions.map((raw) => str((raw as RawQuestion).question)),
  );
  const out: AskLine[] = [];
  for (const [i, raw] of questions.entries()) {
    const q = raw as RawQuestion;
    const text = str(q.question);
    const options = Array.isArray(q.options) ? (q.options as RawOption[]) : [];
    if (!text && options.length === 0) return null;
    if (i > 0) out.push({ kind: "blank", text: "" });

    const header = str(q.header);
    const multi = q.multiSelect === true ? " (pick any)" : "";
    out.push({ kind: "question", text: header ? `${header} · ${text}${multi}` : `${text}${multi}` });
    const answer = answers.get(text);
    const { picked, typed } = resolvePicks(options.map((o) => str(o.label)), answer);
    for (const o of options) {
      const label = str(o.label);
      const desc = str(o.description);
      const chosen = picked.has(label);
      out.push({ kind: "option", label, chosen, text: `  • ${desc ? `${label} — ${desc}` : label}` });
      // The picked option's preview, as Claude Code showed it at decision time.
      const preview = chosen ? str(o.preview) : "";
      for (const line of preview ? preview.split("\n") : []) {
        out.push({ kind: "preview", text: `      ${line}` });
      }
    }
    if (typed) out.push({ kind: "typed", chosen: true, text: `  ↳ ${typed}` });
  }
  const outcome = answers.size === 0 ? unansweredOutcome(result) : null;
  if (outcome) out.push(outcome);
  return out;
}

/** The option labels an answer picked, and what was typed instead. A single pick is written raw, commas and all, so
 *  the whole value is a label first; leftover fragments are pieces of one typed answer and re-join. */
function resolvePicks(labels: string[], answer: AskAnswer | undefined): { picked: Set<string>; typed: string } {
  const picked = new Set<string>();
  if (!answer) return { picked, typed: "" };
  const known = new Set(labels);
  const whole = known.has(answer.value);
  for (const l of labels) {
    if (answer.value === l || (!whole && answer.items.includes(l))) picked.add(l);
  }
  if (whole) return { picked, typed: "" };
  const typed = picked.size === 0 ? answer.value : answer.items.filter((it) => !known.has(it)).join(", ");
  return { picked, typed: typed.trim() };
}

/** One option of an answered question, as the answer bubble shows it. */
export interface AskReplyOption {
  label: string;
  description: string;
  /** Shown under a picked option only, as Claude Code showed it at decision time. */
  preview: string;
  picked: boolean;
}

/** One question of an answered card, every option included. */
export interface AskReplyItem {
  header: string;
  question: string;
  multiSelect: boolean;
  options: AskReplyOption[];
  typed: string;
}

/** What the user replied to an AskUserQuestion card. */
export interface AskReply {
  items: AskReplyItem[];
  /** "Chat about this" or a dismissal, when no question was answered. */
  outcome: AskLine | null;
}

/** The user's side of an AskUserQuestion call, or null when there is none to show: no result yet, an unparsed
 *  result (an error, a future wording), or a malformed input. */
export function askReply(input: Record<string, unknown>, result: string | null): AskReply | null {
  const questions = input.questions;
  if (!result || !Array.isArray(questions) || questions.length === 0) return null;
  const answers = parseAnswers(
    result,
    questions.map((raw) => str((raw as RawQuestion).question)),
  );
  const outcome = answers.size === 0 ? unansweredOutcome(result) : null;
  if (answers.size === 0 && !outcome) return null;
  const items = questions.map((raw): AskReplyItem => {
    const q = raw as RawQuestion;
    const question = str(q.question);
    const raws = Array.isArray(q.options) ? (q.options as RawOption[]) : [];
    const { picked, typed } = resolvePicks(raws.map((o) => str(o.label)), answers.get(question));
    const options = raws.map((o) => {
      const label = str(o.label);
      const on = picked.has(label);
      return { label, description: str(o.description), preview: on ? str(o.preview) : "", picked: on };
    });
    return { header: str(q.header), question, multiSelect: q.multiSelect === true, options, typed };
  });
  return { items, outcome };
}

/** The row for a card left unanswered on purpose: "Chat about this" picked, or the questions dismissed. Claude Code
 *  records both as a rejected tool call worded for the model, so they're recognised by that wording. */
function unansweredOutcome(result: string | null): AskLine | null {
  if (!result) return null;
  if (result.includes("The user wants to clarify these questions")) {
    return { kind: "outcome", chosen: true, text: "  ↳ Chat about this" };
  }
  if (result.startsWith("The user doesn't want to proceed with this tool use")) {
    return { kind: "outcome", chosen: false, text: "  ↳ Dismissed without an answer" };
  }
  return null;
}

/** The lines as plain text — what the transcript renders AND what the find bar
 *  matches, so a hit inside a collapsed question paints at the right offset. */
export function askText(lines: AskLine[]): string {
  return lines.map((l) => l.text).join("\n");
}

/**
 * Each question's answer, read from the tool result — `"<question>"="<value>"`
 * pairs, comma-separated, then a closing sentence. Questions are located
 * literally (they may contain quotes themselves), and each value runs to the
 * next question. A single pick is the label written raw, commas included;
 * several picks are comma-joined, with a pick that contains a comma CSV-quoted
 * (`""Small ones: 1, 2", "Other""`); an answer typed with no option picked
 * reads `=(no option selected) notes: <text>`.
 *
 * Best-effort by design: an unparsed result (an error, or a future wording)
 * simply means nothing is marked, never a wrong option marked.
 */
export function parseAnswers(
  result: string | null | undefined,
  questions: string[],
): Map<string, AskAnswer> {
  const out = new Map<string, AskAnswer>();
  if (!result) return out;
  const found = questions
    .map((q) => ({ q, idx: result.indexOf(`"${q}"=`) }))
    .filter((e) => e.idx >= 0)
    .sort((a, b) => a.idx - b.idx);
  found.forEach((e, i) => {
    const start = e.idx + e.q.length + 3;
    const next = found[i + 1];
    // ", " precedes the next pair; the last value runs into the closing sentence.
    const raw = next ? result.slice(start, next.idx - 2) : result.slice(start).replace(CLOSER, "");
    const answer = parseValue(raw);
    if (answer) out.set(e.q, answer);
  });
  return out;
}

const CLOSER = /\. (?:You can now continue|Read the answers carefully)[\s\S]*$/;

function parseValue(raw: string): AskAnswer | null {
  // A pick with a preview: `"<label>" selected preview:\n<text>` — the text is
  // the option's own preview field, quotes and all, so only the label is read.
  const previewAt = raw.startsWith('"') ? raw.indexOf('" selected preview:') : -1;
  if (previewAt > 0) {
    const label = raw.slice(1, previewAt);
    return { value: label, items: [label] };
  }
  // Unknown closing wording: a quoted value still ends at its last quote.
  if (raw.startsWith('"') && !raw.endsWith('"')) raw = raw.slice(0, raw.lastIndexOf('"') + 1);
  if (raw.length >= 4 && raw.startsWith('""') && raw.endsWith('""')) {
    // Quoted items split only at the quote-comma-quote seam, so their commas survive.
    const items = raw.slice(2, -2).split('", "');
    return { value: items.join(", "), items };
  }
  if (raw.length >= 2 && raw.startsWith('"') && raw.endsWith('"')) {
    const plain = raw.slice(1, -1);
    return { value: plain, items: plain.split(", ") };
  }
  const notes = raw.match(/^\(no option selected\)\s*notes:\s*([\s\S]*)$/);
  if (notes) {
    const value = notes[1].trim();
    return value ? { value, items: [value] } : null;
  }
  return null;
}
