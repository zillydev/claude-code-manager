import { memo, useMemo, useState } from "react";
import type { RenderedBlock } from "../../types";
import ToolCall, { PROSE_BOX } from "../ToolCall";
import { AskAnswer } from "../AskAnswer";
import { askReply, isAskTool } from "../../lib/askQuestion";
import MarkdownBlock from "../MarkdownBlock";
import { AnsiText } from "../AnsiText";
import { proseTask } from "../../lib/agentCall";
import { PlainMarkdown } from "../markdown";
import { taskResultText } from "../../lib/findMatches";
import { taskReportMarkdown } from "../../lib/taskReport";
import { makeSegId } from "../../lib/segments";
import { isWaitingCall, lineCount, SCROLL_PX, type AppearanceMode, type Pad } from "../../lib/appearance";
import BodyBox, { PY_2 } from "../BodyBox";

export const NO_WAITING: ReadonlySet<string> = new Set();

const TASK_STATUS: Record<string, string> = {
  completed: "border-[color-mix(in_srgb,var(--color-assistant)_45%,transparent)] text-[var(--color-assistant)]",
  failed: "border-[color-mix(in_srgb,var(--color-error)_45%,transparent)] text-[var(--color-error)]",
  stopped: "border-[var(--color-border)] text-[var(--color-text-dim)]",
};

export const TaskNotificationBlock = memo(function TaskNotificationBlock({
  uuids,
  turnIndex,
  status,
  summary,
  result,
  forceExpand,
  mode,
  modeSeq,
}: {
  /** Its event uuid — a global-find hit lands on this turn by it. */
  uuids: string;
  turnIndex: number;
  status: string;
  summary: string;
  result: string;
  forceExpand?: boolean;
  mode: AppearanceMode;
  modeSeq: number;
}) {
  const part = mode.taskNotifications;
  // Kept with the switch it was clicked after; any later switch drops it.
  const [clicked, setClicked] = useState<{ seq: number; open: boolean } | null>(null);
  const expanded = clicked?.seq === modeSeq ? clicked.open : part.show === "open";
  const open = expanded || !!forceExpand;
  const lines = useMemo(
    () => (part.height.kind === "clamp" ? lineCount(taskResultText(summary, result)) : 0),
    [part.height.kind, summary, result],
  );
  const report = useMemo(() => (proseTask(summary) ? taskReportMarkdown(result) : null), [summary, result]);
  return (
    <div className="my-1 text-sm" data-msg-uuids={uuids}>
      <button
        onClick={() => setClicked({ seq: modeSeq, open: !expanded })}
        className="flex items-baseline text-left w-full hover:bg-[var(--color-surface-hover)] rounded px-2 py-1 transition-colors text-[var(--color-text-dim)]"
      >
        <span className="w-4 shrink-0 text-center">{open ? "▾" : "▸"}</span>
        <span
          data-task-status={status}
          className={`shrink-0 mr-2 rounded border px-1.5 text-[11px] leading-4 self-center ${TASK_STATUS[status] ?? TASK_STATUS.stopped}`}
        >
          {status || "task"}
        </span>
        <span data-seg-id={makeSegId(turnIndex, null, "task-summary")} className="truncate min-w-0">
          <AnsiText text={summary} />
        </span>
      </button>
      {open && result && (
        <BodyBox
          height={part.height}
          scrollPx={SCROLL_PX.taskNotifications}
          pad={PY_2}
          lines={lines}
          modeSeq={modeSeq}
          forceFull={forceExpand}
        >
          {(style, ref) =>
            report !== null ? (
              <div
                ref={ref}
                data-seg-id={makeSegId(turnIndex, null, "task-result")}
                className={`ml-4 ${PROSE_BOX} border-l-[var(--color-border)]`}
                style={style}
              >
                <PlainMarkdown text={report} />
              </div>
            ) : (
              <pre
                ref={ref}
                data-seg-id={makeSegId(turnIndex, null, "task-result")}
                className="ml-4 px-3 py-2 rounded text-xs whitespace-pre-wrap break-words overflow-hidden border-l-2 border-l-[var(--color-border)] bg-[var(--color-tool-result-bg)] text-[var(--color-text-dim)]"
                style={style}
              >
                <AnsiText text={result} />
              </pre>
            )
          }
        </BodyBox>
      )}
    </div>
  );
});

function ThinkingSummary({
  text,
  turnIndex,
  blockIndex,
  forceExpand,
  mode,
  modeSeq,
  live,
}: {
  text: string;
  turnIndex: number;
  blockIndex: number;
  forceExpand: boolean;
  mode: AppearanceMode;
  modeSeq: number;
  live: boolean;
}) {
  // Kept with the switch it was clicked after; any later switch drops it.
  const [clicked, setClicked] = useState<{ seq: number; open: boolean } | null>(null);
  const expanded = clicked?.seq === modeSeq ? clicked.open : mode.thinkingSummaries === "open";
  const open = expanded || forceExpand;
  return (
    <div
      role="button"
      aria-expanded={open}
      onClick={() => {
        if (!window.getSelection()?.toString()) setClicked({ seq: modeSeq, open: !expanded });
      }}
      className="flex items-baseline mb-2 -mx-2 px-2 py-0.5 rounded cursor-pointer hover:bg-[var(--color-surface-hover)] text-sm text-[var(--color-text-dim)]"
    >
      <span aria-hidden className="w-4 shrink-0 text-center select-none">{open ? "▾" : "▸"}</span>
      <span aria-hidden className="shrink-0 mr-1.5 select-none">∴</span>
      <div
        data-seg-id={makeSegId(turnIndex, blockIndex, "thinking-summary")}
        data-chat-live={live || undefined}
        data-chat-block={live ? "thinking" : undefined}
        className={`prose prose-sm max-w-none min-w-0 [&_*]:!text-[var(--color-text-dim)] ${open ? "" : "line-clamp-1 [&_*]:!my-0"}`}
      >
        <MarkdownBlock text={text} />
      </div>
    </div>
  );
}

export function SummaryBlock({
  turnIndex,
  content,
  mode,
  modeSeq,
  forceExpand,
}: {
  turnIndex: number;
  content: string;
  mode: AppearanceMode;
  modeSeq: number;
  forceExpand: boolean;
}) {
  const height = mode.compactionSummary.height;
  const lines = useMemo(() => (height.kind === "clamp" ? lineCount(content) : 0), [height.kind, content]);
  return (
    <div className="border-t border-b border-[var(--color-border)] py-2 my-2 text-xs text-[var(--color-text-dim)] italic">
      ── compaction summary ──
      <BodyBox
        height={height}
        scrollPx={SCROLL_PX.compactionSummary}
        lines={lines}
        modeSeq={modeSeq}
        forceFull={forceExpand}
        fade="var(--color-bg)"
      >
        {(style, ref) => (
          <div
            ref={ref}
            data-seg-id={makeSegId(turnIndex, null, "summary")}
            className="mt-1 whitespace-pre-wrap break-words"
            style={style}
          >
            {content}
          </div>
        )}
      </BodyBox>
    </div>
  );
}

/** The `border-t pt-1.5` under the command; a max-height counts the border too. */
const SHELL_PAD: Pad = { top: "calc(0.375rem + 1px)", bottom: "0px" };

export function ShellOutput({
  stdout,
  stderr,
  afterCommand,
  mode,
  modeSeq,
}: {
  stdout: string;
  stderr: string;
  afterCommand: boolean;
  mode: AppearanceMode;
  modeSeq: number;
}) {
  const height = mode.shellOutput;
  const lines = useMemo(
    () => (height.kind === "clamp" ? (stdout ? lineCount(stdout) : 0) + (stderr ? lineCount(stderr) : 0) : 0),
    [height.kind, stdout, stderr],
  );
  return (
    <BodyBox
      height={height}
      scrollPx={SCROLL_PX.shellOutput}
      pad={afterCommand ? SHELL_PAD : undefined}
      lines={lines}
      modeSeq={modeSeq}
      fade="var(--color-surface)"
    >
      {(style, ref) => (
        <div
          ref={ref}
          className={`text-xs ${afterCommand ? "mt-1.5 border-t border-[var(--color-border)] pt-1.5" : ""}`}
          style={style}
        >
          {stdout && (
            <pre className="whitespace-pre-wrap wrap-anywhere text-[var(--color-text-dim)]">
              <AnsiText text={stdout} />
            </pre>
          )}
          {stderr && (
            <pre className="whitespace-pre-wrap wrap-anywhere text-[var(--color-error)]">
              <AnsiText text={stderr} />
            </pre>
          )}
        </div>
      )}
    </BodyBox>
  );
}

export const BlockRenderer = memo(function BlockRenderer({
  block,
  turnIndex,
  blockIndex,
  forceExpand,
  mode,
  modeSeq,
  waiting = NO_WAITING,
  pending = false,
}: {
  block: RenderedBlock;
  turnIndex: number;
  blockIndex: number;
  forceExpand: boolean;
  mode: AppearanceMode;
  modeSeq: number;
  waiting?: ReadonlySet<string>;
  /** A call with no result whose reply runs: nothing shows where its result goes. */
  pending?: boolean;
}) {
  const live = !!block.live || undefined;
  switch (block.type) {
    case "text":
      return (
        <div
          data-seg-id={makeSegId(turnIndex, blockIndex, "assistant-text")}
          data-chat-live={live}
          data-chat-block={live && "text"}
          className="prose prose-sm max-w-none mb-2"
        >
          <MarkdownBlock text={block.text} />
        </div>
      );

    case "thinking":
      return null;

    case "narration":
      if (mode.narration === "hidden") return null;
      return (
        <div
          data-seg-id={makeSegId(turnIndex, blockIndex, "narration")}
          className="prose prose-sm max-w-none mb-2 [&_p]:inline"
        >
          <MarkdownBlock text={block.text} />
          <span className="text-[11px] text-[var(--color-thinking)]"> · summary</span>
        </div>
      );

    case "thinking_summary":
      if (mode.narration === "hidden") return null;
      return (
        <ThinkingSummary
          text={block.text}
          turnIndex={turnIndex}
          blockIndex={blockIndex}
          forceExpand={forceExpand}
          mode={mode}
          modeSeq={modeSeq}
          live={!!live}
        />
      );

    case "tool_call": {
      // While a request waits on it, the dock's card is its one look.
      if (isWaitingCall(block, waiting)) return null;
      const reply = isAskTool(block.name) ? askReply(block.input_full, block.result?.text ?? null) : null;
      if (reply) {
        return (
          <AskAnswer reply={reply} turnIndex={turnIndex} blockIndex={blockIndex} />
        );
      }
      if (mode.toolCalls === "hidden") return null;
      return (
        <ToolCall
          block={block}
          turnIndex={turnIndex}
          blockIndex={blockIndex}
          forceExpand={forceExpand}
          mode={mode}
          modeSeq={modeSeq}
          streaming={!!block.streaming}
          pending={pending}
          live={!!live}
        />
      );
    }
  }
});
