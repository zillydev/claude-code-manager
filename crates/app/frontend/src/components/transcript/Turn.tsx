import { memo } from "react";
import type { RenderedTurn } from "../../types";
import { ImageStrip } from "../InlineImage";
import Dropdown, { menuItemClass, hoverRevealClass } from "../Dropdown";
import Spinner from "../Spinner";
import { Ellipsis } from "lucide-react";
import { PeerMessageRow } from "../PeerMessage";
import { makeSegId } from "../../lib/segments";
import { turnDraws, type AppearanceMode } from "../../lib/appearance";
import { turnUuids } from "../../lib/jumpTarget";
import { OutcomeRow } from "../OutcomeRow";
import CommandOutput from "../CommandOutput";
import { shortModel } from "../../lib/modelLabel";
import { copyText } from "../../lib/clipboard";
import { useFlash } from "../../hooks/useFlash";
import { BlockRenderer, NO_WAITING, ShellOutput, SummaryBlock, TaskNotificationBlock } from "./TurnBlocks";

/** Progress of "Copy as image" on one turn, shown in its action row. */
export type ImageCopy = { uuid: string; state: "busy" | "done" | "error"; error?: string };

export const Turn = memo(function Turn({
  turn,
  turnIndex,
  onFork,
  bookmarked,
  onToggleBookmark,
  forkPending,
  imageCopy,
  onCopyImage,
  revealedKeys,
  mode,
  modeSeq,
  waiting = NO_WAITING,
  running = false,
  tucked = false,
}: {
  turn: RenderedTurn;
  turnIndex: number;
  onFork: (forkUuid: string) => void;
  bookmarked: boolean;
  /** `uuids` is every message the turn covers: a bookmark on any of them is the turn's. */
  onToggleBookmark: (uuid: string, uuids: string[]) => void;
  forkPending: boolean;
  imageCopy: ImageCopy | null;
  onCopyImage: (uuid: string) => void;
  /** Find's reveal-on-navigate set — `"ti:bi"` / `"ti:task"` / `"ti:peer"` / `"ti:summary"` keys, see revealKey(). */
  revealedKeys: ReadonlySet<string>;
  mode: AppearanceMode;
  modeSeq: number;
  /** Tool calls a request in the dock asks about. */
  waiting?: ReadonlySet<string>;
  /** This is the reply that runs now: its calls with no result are still running. */
  running?: boolean;
  /** An interrupt line under a reply that draws: pulled up into it. */
  tucked?: boolean;
}) {
  const ts = "timestamp" in turn && turn.timestamp ? formatTime(turn.timestamp) : "--:--";
  const live = "live" in turn && !!turn.live;
  // Full date shown on hover; undefined ⇒ no tooltip (e.g. compaction turns).
  const tsTitle =
    "timestamp" in turn && turn.timestamp ? formatFullDate(turn.timestamp) : undefined;

  switch (turn.type) {
    // Right-aligned in a bubble, chat-app style. Assistant turns are long and
    // full-width, so a small coloured role label was the only thing separating
    // them — too weak to catch while scrolling fast. Side + surface are both
    // readable from the shape of the page alone, without reading any text.
    case "user":
      return (
        <div className="group flex flex-col items-end" data-msg-uuids={turn.uuids.join(" ")}>
          {/* Mirrored from the assistant header: there the role label starts the
              row at the left edge and the actions trail it, so on this side the
              label ends the row at the right edge and the actions lead. */}
          <div data-turn-head className="flex items-baseline gap-2 mb-1 justify-end">
            <TurnActions
              live={live}
              onFork={() => onFork(turn.fork_uuid)}
              bookmarked={bookmarked}
              onToggleBookmark={() => onToggleBookmark(turn.uuid, turn.uuids)}
              messageId={turn.uuid}
              forkPending={forkPending}
              imageCopy={imageCopy}
              onCopyImage={() => onCopyImage(turn.uuid)}
            />
            <span className="text-xs text-[var(--color-text-dim)]" title={tsTitle}>
              {ts}
            </span>
            {bookmarked && (
              <span className="text-[var(--color-accent)] text-xs" title="Bookmarked" data-capture-skip>⚑</span>
            )}
          </div>
          <div className="max-w-[75%] min-w-0 flex flex-col items-end">
            {/* wrap-anywhere, not break-words: `overflow-wrap: break-word`
                doesn't reduce an element's intrinsic min-content width, so a
                flex item still refuses to shrink below one unbreakable token —
                a long URL blew the bubble past max-w-75% and out of the pane.
                `anywhere` counts break opportunities in that measurement.
                Measured: 1215px → 525px in a 700px pane. */}
            <div
              data-seg-id={makeSegId(turnIndex, null, "user-text")}
              data-chat-live={live || undefined}
              data-chat-prompt={live || undefined}
              className="min-w-0 rounded-lg border border-[var(--color-border)] bg-[var(--color-surface)] px-3 py-2 text-sm whitespace-pre-wrap wrap-anywhere"
            >
              {turn.text}
            </div>
            <ImageStrip images={turn.images} label="attached image" />
          </div>
        </div>
      );

    case "assistant": {
      if (!turnDraws(turn, mode, waiting)) return null;
      return (
        <div className="group" data-msg-uuids={turn.uuids.join(" ") || undefined}>
          <div data-turn-head className="flex items-baseline gap-2 mb-1 pl-4 text-xs text-[var(--color-text-dim)]">
            {turn.model && (
              <span className="font-medium text-[var(--color-assistant)]">{shortModel(turn.model)}</span>
            )}
            {turn.effort && <span>{turn.effort}</span>}
            <span className="tabular-nums" title={tsTitle}>
              {ts}
            </span>
            {bookmarked && (
              <span className="text-[var(--color-accent)] text-xs" title="Bookmarked" data-capture-skip>⚑</span>
            )}
            <TurnActions
              live={live}
              onFork={() => onFork(turn.fork_uuid)}
              bookmarked={bookmarked}
              onToggleBookmark={() => onToggleBookmark(turn.uuid, turn.uuids)}
              messageId={turn.uuid}
              forkPending={forkPending}
              imageCopy={imageCopy}
              onCopyImage={() => onCopyImage(turn.uuid)}
            />
          </div>
          <div className="pl-4">
            {turn.blocks.map((block, j) => (
              <BlockRenderer
                key={j}
                block={block}
                turnIndex={turnIndex}
                blockIndex={j}
                forceExpand={revealedKeys.has(`${turnIndex}:${j}`)}
                mode={mode}
                modeSeq={modeSeq}
                waiting={waiting}
                pending={running && block.type === "tool_call" && !block.result}
              />
            ))}
          </div>
        </div>
      );
    }

    case "system":
      return (
        <div className="text-[var(--color-system)] text-sm opacity-70">
          <span className="text-xs" title={tsTitle}>
            {ts}
          </span>{" "}
          system:{" "}
          <span data-seg-id={makeSegId(turnIndex, null, "system")}>{turn.content}</span>
        </div>
      );

    // Also the user's input, so it sits on the same side — otherwise the "mine
    // is on the right" rule breaks every time a slash command appears.
    case "command":
      return (
        <div data-msg-uuids={turnUuids(turn).join(" ")}>
          <div className="flex items-baseline gap-2 justify-end">
            <span className="text-xs text-[var(--color-text-dim)]" title={tsTitle}>
              {ts}
            </span>
            <span className="text-[var(--color-accent)]">›</span>
            <code
              data-seg-id={makeSegId(turnIndex, null, "command")}
              className="text-sm font-medium text-[var(--color-accent)] break-all"
            >
              {turn.command}
            </code>
          </div>
          {turn.output !== undefined && (
            <CommandOutput
              command={turn.command}
              text={turn.output}
              segId={makeSegId(turnIndex, null, "command-output")}
              mode={mode}
              modeSeq={modeSeq}
            />
          )}
        </div>
      );

    // Its command came in an earlier batch of the tail and `appendTurns` found it gone: nothing to draw it under.
    case "command_output":
      return null;

    // A `!` bash-mode block: the command the user ran and its output. Right
    // aligned like any user turn — running `!cmd` IS the user's input — but
    // styled as a terminal rather than prose.
    case "bash":
      return (
        <div className="flex flex-col items-end" data-msg-uuids={turnUuids(turn).join(" ")}>
          {/* Mirrors the user header: label at the right edge, time before it. */}
          <div className="flex items-baseline gap-2 mb-1 justify-end">
            <span className="text-xs text-[var(--color-text-dim)]" title={tsTitle}>
              {ts}
            </span>
            <span className="font-medium text-[var(--color-tool)]">shell</span>
          </div>
          <div className="max-w-[75%] min-w-0 rounded-lg border border-[var(--color-border)] bg-[var(--color-surface)] px-3 py-2 text-sm">
            {turn.command !== null && (
              <div className="flex items-baseline gap-2">
                <span className="text-[var(--color-tool)] shrink-0">$</span>
                <code className="min-w-0 font-medium text-[var(--color-tool)] wrap-anywhere">
                  {turn.command}
                </code>
              </div>
            )}
            {(turn.stdout || turn.stderr) && (
              <ShellOutput
                stdout={turn.stdout}
                stderr={turn.stderr}
                afterCommand={turn.command !== null}
                mode={mode}
                modeSeq={modeSeq}
              />
            )}
          </div>
        </div>
      );

    case "summary":
      return (
        <SummaryBlock
          turnIndex={turnIndex}
          content={turn.content}
          mode={mode}
          modeSeq={modeSeq}
          forceExpand={revealedKeys.has(`${turnIndex}:summary`)}
        />
      );

    case "peer_message":
      return (
        <PeerMessageRow
          turn={turn}
          turnIndex={turnIndex}
          ts={ts}
          tsTitle={tsTitle}
          forceExpand={revealedKeys.has(`${turnIndex}:peer`)}
        />
      );

    case "task_notification":
      return (
        <TaskNotificationBlock
          uuids={turn.uuid}
          turnIndex={turnIndex}
          status={turn.status}
          summary={turn.summary}
          result={turn.result}
          forceExpand={revealedKeys.has(`${turnIndex}:task`)}
          mode={mode}
          modeSeq={modeSeq}
        />
      );

    // Why a session stopped. Claude Code records API failures as synthetic
    // assistant lines, which the transcript otherwise hides — leaving a session
    // that died on "Prompt is too long" with no visible explanation.
    case "api_error":
      return (
        <div className="flex items-baseline gap-2 text-sm" data-turn-api-error>
          <span className="shrink-0 whitespace-nowrap text-xs text-[var(--color-text-dim)]" title={tsTitle}>
            {ts}
          </span>
          <span className="text-[var(--color-error)] shrink-0">⚠</span>
          <span className="min-w-0 text-[var(--color-error)] wrap-anywhere">{turn.text}</span>
        </div>
      );

    // The user stopped the reply: what came of it, in Claude's column, not the user's words.
    case "interrupted":
      return (
        <OutcomeRow tucked={tucked} title={tsTitle} data-turn-interrupted data-msg-uuids={turn.uuids.join(" ")}>
          Stopped by you
        </OutcomeRow>
      );

    case "compaction":
      return (
        <div className="flex items-center gap-3 my-5">
          <div className="flex-1 border-t border-[var(--color-border)]" />
          <span className="text-[10px] text-[var(--color-text-dim)] whitespace-nowrap">
            Conversation compacted · {turn.messages_before} messages above
          </span>
          <div className="flex-1 border-t border-[var(--color-border)]" />
        </div>
      );
  }
});

function TurnActions({
  live,
  onFork,
  bookmarked,
  onToggleBookmark,
  messageId,
  forkPending,
  imageCopy,
  onCopyImage,
}: {
  /** A live turn keeps the row's box but offers nothing until it settles. */
  live: boolean;
  onFork: () => void;
  bookmarked: boolean;
  onToggleBookmark: () => void;
  messageId: string;
  forkPending: boolean;
  imageCopy: ImageCopy | null;
  onCopyImage: () => void;
}) {
  const [copied, flashCopied] = useFlash<true>(1200);
  const btn =
    "inline-flex items-center text-[10px] px-1.5 py-0.5 rounded border border-[var(--color-border)] text-[var(--color-text-dim)] hover:border-[var(--color-accent)] hover:text-[var(--color-accent)] disabled:opacity-50";
  const busy = forkPending || imageCopy?.state === "busy";

  return (
    // `invisible` alongside `opacity-0`: with opacity alone, WKWebView left the
    // text button's pixels painted after the row un-hovered (a trail of ghost
    // "copy id" buttons down the transcript — the ⋯ escaped it only because
    // Dropdown wraps it in a positioned div, which repaints). visibility is not
    // transitioned, so it flips at once and forces the region to invalidate;
    // the fade-in still animates. It also makes the hidden buttons unclickable.
    <span
      data-capture-skip
      inert={live}
      className={`${live ? "invisible" : imageCopy ? "visible opacity-100" : hoverRevealClass} transition-opacity flex gap-2 ml-2 items-center`}
    >
      {/* Fork / Bookmark live behind a ⋯ menu so they're not fat-fingered. Both
          resolve by uuid and work on any turn, including pre-compaction ones.
          (Edit / Delete were removed pending a reimplementation.) */}
      <Dropdown
        trigger={busy ? <Spinner /> : <Ellipsis size={13} />}
        title="Message actions"
        disabled={busy || live}
        triggerClassName={btn}
      >
        {(close) => (
          <>
            <button
              role="menuitem"
              className={menuItemClass}
              disabled={busy}
              title="Create a new session ending at this message, with the history up to here (pre-compaction included)"
              onClick={() => {
                close();
                onFork();
              }}
            >
              Fork from here
            </button>
            <button
              role="menuitem"
              className={menuItemClass}
              title="Flag this message: it gets a tick beside the scrollbar, and is listed in the sidebar bookmark browser"
              onClick={() => {
                close();
                onToggleBookmark();
              }}
            >
              {bookmarked ? "Remove bookmark" : "Bookmark"}
            </button>
            <button
              role="menuitem"
              className={menuItemClass}
              title="Copy this message to the clipboard as a PNG, as it is shown"
              onClick={() => {
                close();
                onCopyImage();
              }}
            >
              Copy as image
            </button>
          </>
        )}
      </Dropdown>
      {imageCopy?.state === "done" && <span className="text-[10px] text-[var(--color-text-dim)]">image copied ✓</span>}
      {imageCopy?.state === "error" && (
        <span className="text-[10px] text-[var(--color-error)]" title={imageCopy.error}>
          copy failed
        </span>
      )}
      {messageId && (
        <button
          onClick={() =>
            copyText(messageId).then(
              () => flashCopied(true),
              (err) => console.error("copy id failed:", err),
            )
          }
          className={btn}
          disabled={live}
          title={`Copy message id: ${messageId}`}
        >
          {copied ? "copied ✓" : "copy id"}
        </button>
      )}
    </span>
  );
}

function formatTime(ts: string): string {
  try {
    const d = new Date(ts);
    return d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  } catch {
    return "--:--";
  }
}

/** Full local date + time for the timestamp hover tooltip (the row shows only
 *  HH:MM). `undefined` when unparseable, so no misleading tooltip is attached. */
function formatFullDate(ts: string): string | undefined {
  const d = new Date(ts);
  if (isNaN(d.getTime())) return undefined;
  return d.toLocaleString(undefined, { dateStyle: "full", timeStyle: "medium" });
}
