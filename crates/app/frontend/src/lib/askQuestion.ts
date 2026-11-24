/** One rendered line of a question card: Claude Code's AskUserQuestion or Antigravity's ask_question. */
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
  /** Antigravity's spelling of `multiSelect`. */
  is_multi_select?: unknown;
  options?: unknown;
}

const str = (v: unknown): string => (typeof v === "string" ? v : "");

/** The tool that asks the user a question, as either CLI names it. */
export const isAskTool = (name: string) => name === "AskUserQuestion" || name === "ask_question";

/** A question's options; Antigravity writes each as a bare string, which is its label. */
function optionsOf(q: RawQuestion): RawOption[] {
  if (!Array.isArray(q.options)) return [];
  return q.options.map((o): RawOption => (typeof o === "string" ? { label: o } : ((o ?? {}) as RawOption)));
}

const isMulti = (q: RawQuestion) => q.multiSelect === true || q.is_multi_select === true;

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
    const options = optionsOf(q);
    if (!text && options.length === 0) return null;
    if (i > 0) out.push({ kind: "blank", text: "" });

    const header = str(q.header);
    const multi = isMulti(q) ? " (pick any)" : "";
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
 *  the whole value is a label first. Several are comma-joined, so the value is read label by label, longest first:
 *  a label holding ", " stays whole. Leftover fragments are pieces of one typed answer and re-join. */
function resolvePicks(labels: string[], answer: AskAnswer | undefined): { picked: Set<string>; typed: string } {
  const picked = new Set<string>();
  if (!answer) return { picked, typed: "" };
  if (labels.includes(answer.value)) return { picked: picked.add(answer.value), typed: "" };
  const byLength = labels.filter(Boolean).sort((a, b) => b.length - a.length);
  const typed: string[] = [];
  let rest = answer.value;
  while (rest !== "") {
    const label = byLength.find((l) => rest === l || rest.startsWith(`${l}, `));
    const cut = rest.indexOf(", ");
    const item = label ?? (cut < 0 ? rest : rest.slice(0, cut));
    if (label) picked.add(label);
    else typed.push(item);
    rest = rest.slice(item.length + 2);
  }
  return { picked, typed: (picked.size === 0 ? answer.value : typed.join(", ")).trim() };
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
    const raws = optionsOf(q);
    const { picked, typed } = resolvePicks(raws.map((o) => str(o.label)), answers.get(question));
    const options = raws.map((o) => {
      const label = str(o.label);
      const on = picked.has(label);
      return { label, description: str(o.description), preview: on ? str(o.preview) : "", picked: on };
    });
    return { header: str(q.header), question, multiSelect: isMulti(q), options, typed };
  });
  return { items, outcome };
}

/** The row for a card left unanswered on purpose: "Chat about this" picked, or the questions dismissed. Claude Code
 *  records both as a rejected tool call worded for the model, so they're recognised by that wording; Antigravity
 *  answers every question `User Skipped`. */
function unansweredOutcome(result: string | null): AskLine | null {
  if (!result) return null;
  const numbered = numberedAnswers(result);
  if (numbered.length > 0 && numbered.every((a) => a.value === SKIPPED)) {
    return { kind: "outcome", chosen: false, text: "  ↳ Dismissed without an answer" };
  }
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
  if (found.length > 0) return out;
  // Antigravity numbers its answers instead of quoting the questions.
  for (const { n, value } of numberedAnswers(result)) {
    const q = questions[n - 1];
    if (q !== undefined && value && value !== SKIPPED) out.set(q, { value, items: value.split(", ") });
  }
  return out;
}

const SKIPPED = "User Skipped";

/** Antigravity's answers: each `A<n>:` line opens the nth question's answer, which runs to the next one. */
function numberedAnswers(result: string): { n: number; value: string }[] {
  const heads = [...result.matchAll(/^A(\d+):[ \t]*/gm)];
  return heads.map((h, i) => ({
    n: Number(h[1]),
    value: result.slice(h.index + h[0].length, heads[i + 1]?.index ?? result.length).trim(),
  }));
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
