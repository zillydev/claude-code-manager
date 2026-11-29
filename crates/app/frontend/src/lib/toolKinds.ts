/** The one contract between a tool card's bodies and in-session find: which view a call's input and result take, and
 *  the exact text each view draws. ToolCall renders a body only through these views and find searches their text, so
 *  a formatted body cannot exist without its find text. Pure. */
import type { RenderedBlock, ToolCallResult } from "../types";
import { markdownText } from "../components/markdown";
import { ansiText } from "./ansi";
import { askLines, askText, isAskTool, type AskLine } from "./askQuestion";
import { bashLines, bashText, isBashTool, type BashLine } from "./bashBody";
import { fileChangesText } from "./fileChanges";
import { summaryIsOwn } from "./agentCall";
import { plainResult, proseInput, proseResult, resultLine } from "./toolBodies";
import { prettyResultText } from "./toolDisplay";
import { diffText, toolDiff, type DiffLine } from "./toolDiff";

export type ToolBlock = Extract<RenderedBlock, { type: "tool_call" }>;

/** What each view of a call's input holds. */
export interface InputViews {
  prose: string;
  diff: DiffLine[];
  bash: BashLine[];
  ask: AskLine[];
  json: string;
}

/** What each view of a call's result holds. */
export interface ResultViews {
  line: string;
  prose: string;
  terminal: string;
}

/** A body's view, tagged by its kind: what a renderer draws and find searches. */
export type View<P> = { [K in keyof P]: { kind: K; value: P[K] } }[keyof P];

/** Per view kind: whether a call takes it (null when not), and the text it draws. */
type Kinds<P, A extends unknown[]> = { [K in keyof P]: { read: (...args: A) => P[K] | null; text: (value: P[K]) => string } };

const same = (s: string) => s;

// The first kind whose `read` gives a value is the view, in key order; the last reads every call.
export const INPUT_KINDS: Kinds<InputViews, [name: string, input: Record<string, unknown>, result: string | null]> = {
  prose: { read: proseInput, text: markdownText },
  diff: { read: toolDiff, text: diffText },
  bash: { read: (name, input) => (isBashTool(name) ? bashLines(input) : null), text: bashText },
  // The answers mark options in the card, so the text depends on the result too.
  ask: { read: (name, input, result) => (isAskTool(name) ? askLines(input, result) : null), text: askText },
  json: { read: (_name, input) => JSON.stringify(input, null, 2), text: same },
};

export const RESULT_KINDS: Kinds<ResultViews, [name: string, result: ToolCallResult]> = {
  line: { read: resultLine, text: same },
  prose: { read: proseResult, text: markdownText },
  // MCP JSON prettified; the renderer resolves terminal escapes, so find reads the text they leave.
  terminal: { read: (name, result) => prettyResultText(plainResult(name, result) ?? result.text), text: ansiText },
};

function viewOf<P, A extends unknown[]>(kinds: Kinds<P, A>, args: A): View<P> {
  const order = Object.keys(kinds) as (keyof P & string)[];
  for (const [i, kind] of order.entries()) {
    const value = kinds[kind].read(...args);
    // An empty read draws an empty box: the call falls through to the last kind, which shows it as it came.
    if (value !== null && (value !== "" || i === order.length - 1)) return { kind, value } as View<P>;
  }
  throw new Error("a view kind list must end in one that reads every call");
}

function textOf<P, A extends unknown[]>(kinds: Kinds<P, A>, view: View<P>): string {
  return (kinds[view.kind].text as (value: P[keyof P]) => string)(view.value);
}

export const inputView = (name: string, input: Record<string, unknown>, result: string | null = null) =>
  viewOf(INPUT_KINDS, [name, input, result]);

export const resultView = (name: string, result: ToolCallResult) => viewOf(RESULT_KINDS, [name, result]);

/** The exact text ToolCall draws for a call's input. */
export const toolInputText = (name: string, input: Record<string, unknown>, result: string | null = null) =>
  textOf(INPUT_KINDS, inputView(name, input, result));

/** The exact text ToolCall draws for a call's result. */
export const toolResultText = (result: ToolCallResult, name = "") => textOf(RESULT_KINDS, resultView(name, result));

/** The header summary as find searches it: only when the body leaves it out (an Agent's description, a message's
 *  summary), else null and the header carries no segment. */
export const ownSummary = (b: ToolBlock) => (summaryIsOwn(b.name, b.input_full) ? b.input_summary : null);

export type ToolField = "tool-summary" | "tool-input" | "tool-result" | "tool-changes";

/** Every segment of a tool card with the text it draws, in the card's order. */
export function toolFieldTexts(b: ToolBlock): [ToolField, string][] {
  const out: [ToolField, string][] = [];
  const summary = ownSummary(b);
  if (summary !== null) out.push(["tool-summary", summary]);
  out.push(["tool-input", toolInputText(b.name, b.input_full, b.result?.text ?? null)]);
  if (b.result) out.push(["tool-result", toolResultText(b.result, b.name)]);
  if (b.result?.file_changes) out.push(["tool-changes", fileChangesText(b.result.file_changes)]);
  return out;
}
