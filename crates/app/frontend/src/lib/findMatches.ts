/** In-session find: matches that come from the DATA MODEL (collapsed tool
 *  bodies), plus the ordering/addressing shared with the DOM-side matches
 *  (see findPaint.ts). Pure; DOM-free. */
import type { RenderedBlock, RenderedTurn, ToolCallResult } from "../types";
import { makeSegId, type SegField } from "./segments";
import { prettyResultText } from "./toolDisplay";
import { ansiText } from "./ansi";
import { diffText, toolDiff } from "./toolDiff";
import { askLines, askReply, askText } from "./askQuestion";
import { bashLines, bashText } from "./bashBody";
import { fileChangesText } from "./fileChanges";
import {
  agentPrompt,
  asyncLaunchId,
  isAgentTool,
  launchLine,
  proseTask,
  sendMessageBody,
  sendReceipt,
  summaryIsOwn,
} from "./agentCall";
import { markdownText } from "../components/markdown";
import { workflowLaunchLine, workflowMarkdown } from "./workflowCall";
import { taskReportMarkdown } from "./taskReport";
import type { Span } from "./findMatcher";
import type { AppearanceMode } from "./appearance";

export interface FindMatch {
  segId: string;
  turnIndex: number;
  blockIndex: number | null;
  field: SegField;
  /** [start, end) offsets into the segment's rendered text. */
  start: number;
  end: number;
}

/** Tool and task text, searched from the model (renderer's exact transforms) only when find includes tools: a
 *  collapsed body may not be in the DOM. Everything else is DOM-sourced. */
export const MODEL_FIELDS: ReadonlySet<SegField> = new Set<SegField>([
  "tool-summary",
  "tool-input",
  "tool-result",
  "tool-changes",
  "task-result",
]);

export function parseSegId(segId: string): {
  turnIndex: number;
  blockIndex: number | null;
  field: SegField;
} {
  const [t, b, f] = segId.split(":");
  return { turnIndex: Number(t), blockIndex: b === "-" ? null : Number(b), field: f as SegField };
}

// Within one block a tool call renders name → summary → input → result → changed files, top to bottom.
const FIELD_RANK: Record<SegField, number> = {
  "user-text": 0,
  "assistant-text": 0,
  narration: 0,
  "thinking-summary": 0,
  system: 0,
  command: 0,
  summary: 0,
  "tool-name": 0,
  "ask-answer": 0,
  "tool-summary": 1,
  "tool-input": 2,
  "tool-result": 3,
  "tool-changes": 4,
  "task-summary": 0,
  "task-result": 1,
};

/** Document order: turn → block → field → offset. */
export function compareMatches(a: FindMatch, b: FindMatch): number {
  return (
    a.turnIndex - b.turnIndex ||
    (a.blockIndex ?? -1) - (b.blockIndex ?? -1) ||
    FIELD_RANK[a.field] - FIELD_RANK[b.field] ||
    a.start - b.start
  );
}

/** The exact text ToolCall renders for a tool's input — one derivation, two
 *  consumers (renderer + find), so painted offsets always line up. File-editing
 *  tools render as a diff, Bash as a shell snippet, AskUserQuestion as its
 *  question card; everything else as pretty JSON. */
export function toolInputText(
  name: string,
  input: Record<string, unknown>,
  result: string | null = null,
): string {
  const d = toolDiff(name, input);
  if (d) return diffText(d);
  if (name === "Bash") {
    const lines = bashLines(input);
    if (lines) return bashText(lines);
  }
  if (name === "AskUserQuestion") {
    // The answers are part of the card, so the matcher sees the same text.
    const lines = askLines(input, result);
    if (lines) return askText(lines);
  }
  if (isAgentTool(name)) {
    const prompt = agentPrompt(input);
    if (prompt) return markdownText(prompt);
  }
  if (name === "SendMessage") {
    const body = sendMessageBody(input);
    if (body) return markdownText(body);
  }
  if (name === "Workflow") {
    const md = workflowMarkdown(input);
    if (md) return markdownText(md);
  }
  return JSON.stringify(input, null, 2);
}

/** The exact text ToolCall renders for a tool's result (MCP JSON prettified, terminal escapes resolved, an Agent's
 *  report as markdown). */
export function toolResultText(result: ToolCallResult, name = ""): string {
  if (isAgentTool(name) && !result.is_error) {
    const id = asyncLaunchId(result.text);
    return id ? launchLine(id) : markdownText(result.text);
  }
  if (name === "SendMessage" && !result.is_error) {
    const line = sendReceipt(result.text);
    if (line) return line;
  }
  if (name === "Workflow" && !result.is_error) {
    const line = workflowLaunchLine(result.text);
    if (line) return line;
  }
  return ansiText(prettyResultText(result.text));
}

/** The exact text a task notification's body renders: an agent's report as markdown, anything else as terminal text. */
export function taskResultText(summary: string, result: string): string {
  return proseTask(summary) ? markdownText(taskReportMarkdown(result)) : ansiText(result);
}

/** Matches inside collapsed bodies, read from the model. `turns` must be the
 *  array the transcript actually renders (mode-filtered), since turnIndex
 *  addresses `data-seg-id`s minted from that same array. A hidden tool call
 *  stays in its turn, so `toolCalls` is what keeps it out. */
export function modelMatches(
  turns: RenderedTurn[],
  find: (t: string) => Span[],
  toolCalls: AppearanceMode["toolCalls"] = "shown",
): FindMatch[] {
  const out: FindMatch[] = [];
  const push = (turnIndex: number, blockIndex: number | null, field: SegField, text: string) => {
    for (const s of find(text)) {
      out.push({ segId: makeSegId(turnIndex, blockIndex, field), turnIndex, blockIndex, field, start: s.start, end: s.end });
    }
  };
  turns.forEach((turn, ti) => {
    if (turn.type === "task_notification") {
      if (turn.result) push(ti, null, "task-result", taskResultText(turn.summary, turn.result));
    } else if (turn.type === "assistant") {
      turn.blocks.forEach((b, bi) => {
        // An answered question's bubble is always on screen, so the DOM side finds it.
        if (b.type !== "tool_call" || toolCalls === "hidden" || isAnswered(b)) return;
        if (summaryIsOwn(b.name, b.input_full)) push(ti, bi, "tool-summary", b.input_summary);
        push(ti, bi, "tool-input", toolInputText(b.name, b.input_full, b.result?.text ?? null));
        if (b.result) push(ti, bi, "tool-result", toolResultText(b.result, b.name));
        if (b.result?.file_changes) push(ti, bi, "tool-changes", fileChangesText(b.result.file_changes));
      });
    }
  });
  return out;
}

/** Whether a tool call renders at all: an answered question stays as the user's reply when tool calls are hidden. */
export function toolCallShown(
  b: Extract<RenderedBlock, { type: "tool_call" }>,
  toolCalls: AppearanceMode["toolCalls"],
): boolean {
  return toolCalls === "shown" || isAnswered(b);
}

/** An AskUserQuestion with a reply to show, which renders as the user's answer bubble instead of a tool row. */
export function isAnswered(b: Extract<RenderedBlock, { type: "tool_call" }>): boolean {
  return b.name === "AskUserQuestion" && askReply(b.input_full, b.result?.text ?? null) !== null;
}

/** Which collapsible must be open for this match to be visible: `"ti:bi"` for
 *  a tool call's body, `"ti:task"` for a task notification's result,
 *  `"ti:summary"` for a compaction summary (which a mode may clamp), null for
 *  always-visible text. Transcript turns these into `forceExpand` props. */
export function revealKey(m: FindMatch): string | null {
  if (m.field === "tool-input" || m.field === "tool-result" || m.field === "tool-changes") {
    return `${m.turnIndex}:${m.blockIndex}`;
  }
  if (m.field === "task-result") return `${m.turnIndex}:task`;
  if (m.field === "summary") return `${m.turnIndex}:summary`;
  if (m.field === "thinking-summary") return `${m.turnIndex}:${m.blockIndex}`;
  return null;
}

/** The always-visible segment that marks a match while its body is collapsed: the tool call's name, or the task's
 *  summary. Null for fields that are never collapsed. */
export function standInSegId(m: FindMatch): string | null {
  if (m.field === "tool-input" || m.field === "tool-result" || m.field === "tool-changes") {
    return makeSegId(m.turnIndex, m.blockIndex, "tool-name");
  }
  if (m.field === "task-result") return makeSegId(m.turnIndex, null, "task-summary");
  return null;
}

/** Positional equality, so recompute effects can keep the previous array
 *  (and not re-render) when nothing moved. */
export function sameMatches(a: FindMatch[], b: FindMatch[]): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) {
    const x = a[i], y = b[i];
    if (x.segId !== y.segId || x.start !== y.start || x.end !== y.end) return false;
  }
  return true;
}
