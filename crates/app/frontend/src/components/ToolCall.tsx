import { useContext, useMemo, useState, type ReactNode } from "react";
import { Check, Circle, PenLine, Square, type LucideIcon } from "lucide-react";
import type { RenderedBlock, ToolCallResult } from "../types";
import { makeSegId } from "../lib/segments";
import { prettyToolName } from "../lib/toolDisplay";
import {
  inputView,
  ownSummary,
  resultView,
  toolInputText,
  toolResultText,
  type InputViews,
  type ResultViews,
  type View,
} from "../lib/toolKinds";
import { diffSources, type DiffLine } from "../lib/toolDiff";
import { highlightToLines, languageForPath, type Token } from "../lib/syntax";
import { wordEmphasis } from "../lib/wordDiff";
import type { AskLine, AskReply } from "../lib/askQuestion";
import type { BashLine } from "../lib/bashBody";
import { ImageStrip } from "./InlineImage";
import { AgentEffortsContext, SessionNamesContext } from "../hooks/useAgentEfforts";
import { PlainMarkdown } from "./markdown";
import { agentChips, isAgentTool, isSendMessageTool, sendMessageTo } from "../lib/agentCall";
import { taskRow } from "../lib/taskCalls";
import { AnsiText } from "./AnsiText";
import DiffRow from "./DiffRow";
import { ChangesBadge, FileChangesBody } from "./FileChanges";
import BodyBox, { PY_2 } from "./BodyBox";
import { changeCounts, filesLabel } from "../lib/fileChanges";
import { lineCount, SCROLL_PX, toolParts, type AppearanceMode, type Height } from "../lib/appearance";

interface Props {
  block: Extract<RenderedBlock, { type: "tool_call" }>;
  turnIndex: number;
  blockIndex: number;
  forceExpand?: boolean;
  mode: AppearanceMode;
  /** The window's switch count; clicks made before the last switch no longer apply. */
  modeSeq: number;
  /** Its input is still arriving: the header counts the lines come so far. */
  streaming?: boolean;
  /** Its reply runs and it has no result yet: an opened card shows nothing where the result goes. */
  pending?: boolean;
  /** Drawn from the chat stream, not the file yet. */
  live?: boolean;
}

type Opened = { input: boolean; output: boolean; changes: boolean };
const ALL: Opened = { input: true, output: true, changes: true };
const NONE: Opened = { input: false, output: false, changes: false };

/** Lines of the longest string the input holds so far, as a streaming card's header counts them. */
export function streamedLines(input: Record<string, unknown>): number {
  let longest = "";
  for (const v of Object.values(input)) if (typeof v === "string" && v.length > longest.length) longest = v;
  return lineCount(longest);
}

export default function ToolCall({ block, turnIndex, blockIndex, forceExpand, mode, modeSeq, streaming, pending, live }: Props) {
  const parts = useMemo(() => toolParts(mode, block), [mode, block]);
  const streamed = streaming ? streamedLines(block.input_full) : 0;
  const ranAt = useContext(AgentEffortsContext).get(block.id);
  const names = useContext(SessionNamesContext);
  const to = isSendMessageTool(block.name) ? sendMessageTo(block.input_full) : null;
  const task = taskRow(block.name, block.input_full, block.result?.text ?? null, names);
  const [clicks, setClicks] = useState<{ seq: number; opened: Opened } | null>(null);
  const own: Opened =
    clicks?.seq === modeSeq
      ? clicks.opened
      : {
          input: parts.input.show === "open",
          output: parts.output.show === "open",
          changes: parts.changes?.show === "open",
        };
  const opened = forceExpand ? ALL : own;
  const changes = block.result?.file_changes ?? null;
  const anyOpen = (o: Opened) => o.input || o.output || (!!changes && o.changes);
  const open = anyOpen(opened);
  const openPart = (part: keyof Opened) => setClicks({ seq: modeSeq, opened: { ...own, [part]: true } });

  // Counted only where shown: a sub-row's label or a clamp's "show all N lines".
  const needInputLines = open && (!opened.input || parts.input.height.kind === "clamp");
  const inputLines = useMemo(
    () => (needInputLines ? lineCount(toolInputText(block.name, block.input_full, block.result?.text ?? null)) : 0),
    [needInputLines, block],
  );
  const needOutputLines = open && (!opened.output || parts.output.height.kind === "clamp");
  const outputLines = useMemo(
    () => (needOutputLines && block.result ? lineCount(toolResultText(block.result, block.name)) : 0),
    [needOutputLines, block],
  );

  return (
    <div className="my-1" data-live-block={live || undefined}>
      <button
        onClick={() => setClicks({ seq: modeSeq, opened: anyOpen(own) ? NONE : ALL })}
        className="flex items-baseline text-left w-full hover:bg-[var(--color-surface-hover)] rounded px-2 py-1 transition-colors"
      >
        <span className="text-[var(--color-tool)] w-4 shrink-0 text-center">
          {open ? "▾" : "▸"}
        </span>
        <span
          data-seg-id={makeSegId(turnIndex, blockIndex, "tool-name")}
          data-chat-live={live || undefined}
          data-chat-block={live ? "tool" : undefined}
          className="text-[var(--color-tool)] font-semibold text-sm shrink-0 mr-1.5"
        >
          {prettyToolName(block.name)}:
        </span>
        <span
          data-seg-id={ownSummary(block) !== null ? makeSegId(turnIndex, blockIndex, "tool-summary") : undefined}
          className="text-[var(--color-text-dim)] text-xs truncate min-w-0"
        >
          {task?.header ?? block.input_summary}
        </span>
        {task?.status && <StatusChip status={task.status} />}
        {task && task.chips.length > 0 && <AgentChips chips={task.chips} />}
        {isAgentTool(block.name) && <AgentChips chips={agentChips(block.input_full, block.result?.text ?? null, ranAt)} />}
        {to && <AgentChips chips={[`→ ${names.background.get(to) ?? to}`]} />}
        {changes && <ChangesBadge changes={changes} />}
        {streamed > 1 && (
          <span data-tool-streaming className="ml-2 shrink-0 text-[11px] text-[var(--color-text-dim)] tabular-nums">
            {streamed} lines…
          </span>
        )}
      </button>

      {open && (
        <div className="ml-4">
          {opened.input ? (
            <ToolInput
              name={block.name}
              input={block.input_full}
              resultText={block.result?.text ?? null}
              segId={makeSegId(turnIndex, blockIndex, "tool-input")}
              height={parts.input.height}
              lines={inputLines}
              modeSeq={modeSeq}
              forceFull={forceExpand}
            />
          ) : (
            <PartRow label={`input · ${linesLabel(inputLines)}`} onClick={() => openPart("input")} />
          )}
          {pending && !block.result ? null : !opened.output ? (
            <PartRow
              label={block.result ? `output · ${linesLabel(outputLines)}` : "output · no result"}
              onClick={() => openPart("output")}
            />
          ) : block.result ? (
            <ToolResult
              name={block.name}
              result={block.result}
              segId={makeSegId(turnIndex, blockIndex, "tool-result")}
              height={parts.output.height}
              lines={outputLines}
              modeSeq={modeSeq}
              forceFull={forceExpand}
            />
          ) : (
            <div className="px-3 py-1.5 text-xs text-[var(--color-text-dim)] italic">
              (no result)
            </div>
          )}
          {changes &&
            (opened.changes ? (
              <FileChangesBody
                changes={changes}
                segId={makeSegId(turnIndex, blockIndex, "tool-changes")}
                height={parts.changes?.height}
                modeSeq={modeSeq}
                forceFull={forceExpand}
              />
            ) : (
              <PartRow
                label={`changes · ${filesLabel(changeCounts(changes).files)}`}
                onClick={() => openPart("changes")}
              />
            ))}
        </div>
      )}
    </div>
  );
}

/** An answered AskUserQuestion on the user's side, since the answer is the user's input. Each row ends in a `\n`
 *  that draws nothing, so find never matches across two rows run together in textContent. */
export function AskAnswer({ reply, turnIndex, blockIndex }: { reply: AskReply; turnIndex: number; blockIndex: number }) {
  return (
    <div className="flex justify-end my-3">
      <div
        data-seg-id={makeSegId(turnIndex, blockIndex, "ask-answer")}
        className="max-w-[75%] min-w-0 rounded-lg border border-[var(--color-border)] bg-[var(--color-surface)] px-3 py-2.5 text-sm divide-y divide-[var(--color-border)]"
      >
        {reply.items.map((it, i) => (
          <div key={i} className="py-2 first:pt-0 last:pb-0">
            {it.header && (
              <span className="block mb-0.5 text-[11px] uppercase tracking-wider text-[var(--color-text-dim)]">
                {it.header}
                {it.multiSelect ? " · pick any" : ""}
                {"\n"}
              </span>
            )}
            <span className="block mb-1.5 font-medium text-[var(--color-text)] wrap-anywhere">
              {it.question}
              {"\n"}
            </span>
            <div data-answer-options className="flex flex-col gap-1">
              {it.options.map((o, j) => (
                <div key={j}>
                  <AnswerRow
                    picked={o.picked}
                    icon={o.picked ? Check : it.multiSelect ? Square : Circle}
                    kind="option"
                  >
                    <span className={o.picked ? "font-medium" : undefined}>{o.label}</span>
                    {o.description && <span className="opacity-75"> — {o.description}</span>}
                  </AnswerRow>
                  {o.preview && (
                    <pre className="ml-8 mt-1 border-l-2 border-[var(--color-border)] pl-2 text-xs text-[var(--color-text-dim)] whitespace-pre-wrap wrap-anywhere">
                      {o.preview}
                      {"\n"}
                    </pre>
                  )}
                </div>
              ))}
              {it.typed && (
                <AnswerRow picked icon={PenLine} kind="typed">
                  <span className="text-[var(--color-text)] whitespace-pre-wrap">{it.typed}</span>
                </AnswerRow>
              )}
            </div>
          </div>
        ))}
        {reply.outcome && (
          <span className="block pt-2 italic text-[var(--color-text-dim)]">
            {reply.outcome.text.replace(/^\s*↳ /, "")}
          </span>
        )}
      </div>
    </div>
  );
}

/** One row of an answer bubble: a fixed-size icon centred on the first line, so a wrapped description keeps it
 *  in place. Picked rows are filled; the column's gap keeps two of them from merging into one block. */
function AnswerRow({
  picked,
  icon: Icon,
  kind,
  children,
}: {
  picked: boolean;
  icon: LucideIcon;
  kind: "option" | "typed";
  children: React.ReactNode;
}) {
  return (
    <div
      data-answer-row={kind}
      data-picked={picked || undefined}
      className={`flex items-start gap-2 rounded-md px-2 py-1 ${
        picked
          ? "text-[var(--color-accent)] bg-[color-mix(in_srgb,var(--color-accent)_14%,transparent)]"
          : "text-[var(--color-text-dim)]"
      }`}
    >
      <span aria-hidden className="flex h-[1lh] w-4 shrink-0 items-center justify-center">
        <Icon size={14} strokeWidth={picked ? 2.75 : 2} />
      </span>
      <span className="min-w-0 wrap-anywhere">{children}</span>
      {"\n"}
    </div>
  );
}

// Agent prompts and reports are prose written as markdown, so they read as prose rather than a monospace dump.
export const PROSE_BOX =
  "prose prose-sm max-w-none !text-[0.8125rem] !leading-relaxed px-3 py-2 mb-1 rounded overflow-hidden wrap-anywhere border-l-2 bg-[var(--color-tool-result-bg)] " +
  "prose-headings:!text-[1em] prose-headings:font-semibold prose-headings:mt-3 prose-headings:mb-1 prose-p:my-1.5 prose-ul:my-1.5 prose-ol:my-1.5 prose-li:my-0 prose-pre:my-1.5 prose-pre:leading-snug [&>:first-child]:mt-0 [&>:last-child]:mb-0";

const TODO_STATUS: Record<string, string> = {
  in_progress: "border-[color-mix(in_srgb,var(--color-accent)_45%,transparent)] text-[var(--color-accent)]",
  running: "border-[color-mix(in_srgb,var(--color-accent)_45%,transparent)] text-[var(--color-accent)]",
  failed: "border-[color-mix(in_srgb,var(--color-error)_45%,transparent)] text-[var(--color-error)]",
  completed: "border-[color-mix(in_srgb,var(--color-assistant)_45%,transparent)] text-[var(--color-assistant)]",
  deleted: "border-[var(--color-border)] text-[var(--color-text-dim)] line-through",
};

function StatusChip({ status }: { status: string }) {
  return (
    <span
      data-todo-status={status}
      className={`ml-2 shrink-0 rounded border px-1.5 text-[11px] leading-4 ${TODO_STATUS[status] ?? "border-[var(--color-border)] text-[var(--color-text-dim)]"}`}
    >
      {status.replace(/_/g, " ")}
    </span>
  );
}

function AgentChips({ chips }: { chips: string[] }) {
  return (
    <span className="flex items-baseline gap-1 ml-2 shrink-0">
      {chips.map((c) => (
        <span
          key={c}
          className="rounded border border-[var(--color-border)] px-1.5 text-[11px] leading-4 text-[var(--color-text-dim)]"
        >
          {c}
        </span>
      ))}
    </span>
  );
}

const linesLabel = (n: number) => `${n} ${n === 1 ? "line" : "lines"}`;

/** A closed part of an open tool call, in modes that open some parts and not others. */
function PartRow({ label, onClick }: { label: string; onClick: () => void }) {
  return (
    <button
      type="button"
      onClick={onClick}
      className="flex items-baseline text-left w-full rounded px-2 py-0.5 mb-1 text-xs text-[var(--color-text-dim)] hover:bg-[var(--color-surface-hover)] transition-colors"
    >
      <span className="w-4 shrink-0 text-center">▸</span>
      {label}
    </button>
  );
}

interface Sizing {
  height: Height;
  lines: number;
  modeSeq: number;
  forceFull?: boolean;
}

const SCROLL: Height = { kind: "scroll" };

/** How a card draws each view: keyed by the registry's kinds, so a body exists only with find text behind it. */
type Bodies<P, C> = { [K in keyof P]: (value: P[K], ctx: C) => ReactNode };

function drawView<P, C>(bodies: Bodies<P, C>, view: View<P>, ctx: C): ReactNode {
  return (bodies[view.kind] as (value: P[keyof P], ctx: C) => ReactNode)(view.value, ctx);
}

interface InputCtx {
  name: string;
  input: Record<string, unknown>;
  segId?: string;
  sizing: Sizing;
}

export const INPUT_BODIES: Bodies<InputViews, InputCtx> = {
  prose: (markdown, { segId, sizing }) => (
    <BodyBox {...sizing} scrollPx={SCROLL_PX.toolInput} pad={PY_2}>
      {(style, ref) => (
        <div ref={ref} data-seg-id={segId} className={`${PROSE_BOX} border-l-[var(--color-tool)]`} style={style}>
          <PlainMarkdown text={markdown} />
        </div>
      )}
    </BodyBox>
  ),
  diff: (lines, ctx) => (
    <InputPre ctx={ctx} scrollPx={SCROLL_PX.diffs}>
      <DiffBody lines={lines} name={ctx.name} input={ctx.input} />
    </InputPre>
  ),
  bash: (lines, ctx) => (
    <InputPre ctx={ctx}>
      <BashBody lines={lines} />
    </InputPre>
  ),
  ask: (lines, ctx) => (
    <InputPre ctx={ctx}>
      <AskBody lines={lines} />
    </InputPre>
  ),
  json: (text, ctx) => <InputPre ctx={ctx}>{text}</InputPre>,
};

/** A call's input as its card's body draws it: a prompt, a diff, a script, a question or JSON. */
export function ToolInput({
  name,
  input,
  resultText = null,
  segId,
  height = SCROLL,
  lines = 0,
  modeSeq = 0,
  forceFull = false,
}: {
  name: string;
  input: Record<string, unknown>;
  /** The tool's result, for AskUserQuestion to mark which option was picked. */
  resultText?: string | null;
  segId?: string;
} & Partial<Sizing>) {
  const sizing = { height, lines, modeSeq, forceFull };
  return drawView(INPUT_BODIES, inputView(name, input, resultText), { name, input, segId, sizing });
}

function InputPre({ ctx, scrollPx = SCROLL_PX.toolInput, children }: { ctx: InputCtx; scrollPx?: number; children: ReactNode }) {
  return (
    <BodyBox {...ctx.sizing} scrollPx={scrollPx} pad={PY_2}>
      {(style, ref) => (
        <pre
          ref={ref}
          data-seg-id={ctx.segId}
          className="px-3 py-2 rounded text-xs whitespace-pre-wrap break-words overflow-hidden border-l-2 border-l-[var(--color-tool)] bg-[var(--color-tool-result-bg)] text-[var(--color-text)] mb-1"
          style={style}
        >
          {children}
        </pre>
      )}
    </BodyBox>
  );
}

/** The diff lines, syntax-highlighted, each tinted across the full width the
 *  way a diff view should be.
 *
 *  Every line still carries its own trailing newline, because the element's
 *  textContent must equal `diffText(lines)` EXACTLY — the find bar paints
 *  model-side matches onto those offsets. That costs nothing visually: a line
 *  break at the END of a block box is trimmed by CSS, so the character lives in
 *  the DOM text without drawing an empty row (verified in a browser — every
 *  line box measures exactly one row tall). */
function DiffBody({
  lines,
  name,
  input,
}: {
  lines: DiffLine[];
  name: string;
  input: Record<string, unknown>;
}) {
  // Highlight each side once, whole: a multi-line string or block comment only
  // parses with its context. Lines then index into their side's tokens.
  const tokens = useMemo(() => {
    const src = diffSources(name, input);
    if (!src) return null;
    const lang = languageForPath(src.path);
    if (!lang) return null;
    return { old: highlightToLines(src.old, lang), new: highlightToLines(src.new, lang) };
  }, [name, input]);
  const emph = useMemo(() => wordEmphasis(lines), [lines]);

  return (
    <>
      {lines.map((l, i) => (
        <DiffRow
          key={i}
          line={l}
          tokens={tokens && l.side ? tokens[l.side][l.index ?? -1] : undefined}
          emph={emph[i]}
          tail={i === lines.length - 1 ? "" : "\n"}
        />
      ))}
    </>
  );
}

interface ResultCtx {
  result: ToolCallResult;
  segId: string;
  sizing: Sizing;
}

export const RESULT_BODIES: Bodies<ResultViews, ResultCtx> = {
  line: (text, { segId }) => (
    <div data-seg-id={segId} className="px-2 py-0.5 mb-1 text-xs text-[var(--color-text-dim)]">
      {text}
    </div>
  ),
  prose: (markdown, { segId, sizing }) => (
    <BodyBox {...sizing} scrollPx={SCROLL_PX.toolOutput} pad={PY_2}>
      {(style, ref) => (
        <div ref={ref} data-seg-id={segId} className={`${PROSE_BOX} border-l-[var(--color-border)]`} style={style}>
          <PlainMarkdown text={markdown} />
        </div>
      )}
    </BodyBox>
  ),
  terminal: (text, { result, segId, sizing }) => (
    <BodyBox {...sizing} scrollPx={SCROLL_PX.toolOutput} pad={PY_2}>
      {(style, ref) => (
        <div
          ref={ref}
          className={`px-3 py-2 rounded text-xs border-l-2 ${
            result.is_error
              ? "border-l-[var(--color-error)] bg-[var(--color-tool-result-bg)] text-[var(--color-error)]"
              : "border-l-[var(--color-border)] bg-[var(--color-tool-result-bg)] text-[var(--color-text-dim)]"
          }`}
          style={style}
        >
          <pre data-seg-id={segId} className="whitespace-pre-wrap break-words overflow-hidden">
            <AnsiText text={text} />
          </pre>
          <ImageStrip images={result.images} label="tool result image" />
        </div>
      )}
    </BodyBox>
  ),
};

function ToolResult({
  name,
  result,
  segId,
  ...sizing
}: { name: string; result: ToolCallResult; segId: string } & Sizing) {
  return drawView(RESULT_BODIES, resultView(name, result), { result, segId, sizing });
}

/** An AskUserQuestion call as the question card it is, rather than raw JSON:
 *  the question, then its options, with the one the user picked accented.
 *
 *  Same rule as the diff body — each line carries its own newline so the
 *  element's textContent equals `askText(lines)` exactly, and the chosen option
 *  is marked with COLOUR only. A "✓" in the text would shift every find offset
 *  after it, since the matcher never sees the result. */
function AskBody({ lines }: { lines: AskLine[] }) {
  return (
    <>
      {lines.map((l, i) => {
        const picked = !!l.chosen;
        const tail = i === lines.length - 1 ? "" : "\n";
        return (
          <span
            key={i}
            className={`block ${
              l.kind === "question"
                ? "font-medium text-[var(--color-text)]"
                : l.kind === "preview"
                  ? "text-[var(--color-text-dim)] border-l-2 border-[var(--color-border)] ml-4"
                  : picked
                    ? "text-[var(--color-accent)] bg-[color-mix(in_srgb,var(--color-accent)_12%,transparent)]"
                    : "text-[var(--color-text-dim)]"
            }`}
          >
            {l.text}
            {tail}
          </span>
        );
      })}
    </>
  );
}

/** A Bash call as the shell snippet it is: its description and settings as
 *  dim `#` comments, then the script highlighted as bash.
 *
 *  Same rule as the other bodies — each line carries its own newline so the
 *  element's textContent equals `bashText(lines)` exactly, keeping find-bar
 *  offsets aligned. */
function BashBody({ lines }: { lines: BashLine[] }) {
  // Highlight the script as one unit: a heredoc or a quoted block only parses
  // with its neighbours, and half of these calls are multi-line.
  const tokens = useMemo(() => {
    const script = lines
      .filter((l) => l.kind === "cmd")
      .map((l) => l.text)
      .join("\n");
    return highlightToLines(script, "bash");
  }, [lines]);

  let cmdIndex = -1;
  return (
    <>
      {lines.map((l, i) => {
        const tail = i === lines.length - 1 ? "" : "\n";
        if (l.kind === "note") {
          return (
            <span key={i} className="block text-[var(--color-text-dim)] italic">
              {l.text}
              {tail}
            </span>
          );
        }
        cmdIndex += 1;
        const line = tokens[cmdIndex];
        return (
          <span key={i} className="block">
            {line && line.length > 0 ? (
              line.map((t: Token, k: number) => (
                <span key={k} className={t.cls}>
                  {t.text}
                </span>
              ))
            ) : (
              l.text
            )}
            {tail}
          </span>
        );
      })}
    </>
  );
}
