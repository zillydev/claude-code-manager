import { memo, useContext, useLayoutEffect, useRef, useState } from "react";
import type { RenderedTurn } from "../types";
import { SessionNamesContext } from "../hooks/useAgentEfforts";
import { makeSegId } from "../lib/segments";
import { markdownText, PlainMarkdown } from "./markdown";

type Peer = Extract<RenderedTurn, { type: "peer_message" }>;

/** Claude Code's teammate colours, as explicit hex like tag colours. */
const TEAM_COLORS: Record<string, string> = {
  red: "#f85149",
  blue: "#58a6ff",
  green: "#7ee787",
  yellow: "#d29922",
  purple: "#d2a8ff",
  orange: "#ffa657",
  pink: "#f778ba",
  cyan: "#76e3ea",
};

function senderColor(turn: Peer): string {
  if (turn.kind === "session") return "var(--color-user)";
  return (turn.color && TEAM_COLORS[turn.color]) || "var(--color-tool)";
}

/** A message another Claude session sent this one, as a `← sender` row: the reply to a SendMessage's `→ recipient`. */
export const PeerMessageRow = memo(function PeerMessageRow({
  turn,
  turnIndex,
  ts,
  tsTitle,
  forceExpand,
}: {
  turn: Peer;
  turnIndex: number;
  ts: string;
  tsTitle?: string;
  /** Find stepped onto a match in the body. */
  forceExpand?: boolean;
}) {
  const names = useContext(SessionNamesContext);
  const [clicked, setClicked] = useState(false);
  const color = senderColor(turn);
  // A subagent is known by what its Agent call was for, as SendMessage's chip names it.
  const from = turn.kind === "subagent" ? (names.background.get(turn.from) ?? turn.from) : turn.from;
  const kind = turn.tag ? `${turn.kind} · ${turn.tag}` : turn.kind;
  const body = turn.body.trim();
  const multiline = body.includes("\n");
  // A one-line message that does not fit its row is cut off like a multi-line one, and opens the same way.
  const preview = useRef<HTMLSpanElement>(null);
  const [overflows, setOverflows] = useState(false);
  const long = multiline || overflows;
  const open = long && (clicked || !!forceExpand);
  useLayoutEffect(() => {
    const el = preview.current;
    if (!el || multiline) return;
    const measure = () => setOverflows(el.scrollWidth > el.clientWidth);
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, [multiline, open, body]);
  const bodySeg = makeSegId(turnIndex, null, "peer-body");
  return (
    <div className="@container my-1 text-sm" data-msg-uuids={turn.uuid}>
      <div
        role={long ? "button" : undefined}
        onClick={long ? () => setClicked(!open) : undefined}
        className={`flex items-baseline gap-2 w-full rounded px-2 py-1 ${long ? "cursor-pointer hover:bg-[var(--color-surface-hover)] transition-colors" : ""}`}
      >
        <span className="w-4 shrink-0 text-center text-[var(--color-text-dim)]">{long ? (open ? "▾" : "▸") : ""}</span>
        <span
          data-seg-id={makeSegId(turnIndex, null, "peer-from")}
          title={`${from} · ${kind}`}
          className="shrink-0 max-w-[16rem] @max-lg:max-w-[8rem] truncate rounded border px-1.5 text-[11px] leading-4"
          style={{ color, borderColor: color }}
        >
          ← {from}
        </span>
        {/* A narrow pane keeps the room for the message; the chip's tooltip still says what sent it. */}
        <span className="shrink-0 text-xs text-[var(--color-text-dim)] @max-lg:hidden">{kind}</span>
        {!open && body && (
          // Cut off, the text is not all on screen: find reaches it through the opened body instead.
          <span
            ref={preview}
            data-seg-id={long ? undefined : bodySeg}
            className="min-w-0 flex-1 truncate prose prose-sm max-w-none [&_p]:inline"
          >
            {multiline ? markdownText(body.split("\n")[0]) : <PlainMarkdown text={body} />}
          </span>
        )}
        <span className="ml-auto shrink-0 pl-2 text-xs text-[var(--color-text-dim)] tabular-nums" title={tsTitle}>
          {ts}
        </span>
      </div>
      {open && (
        <div
          data-seg-id={bodySeg}
          className="ml-6 mr-2 px-3 py-1 border-l-2 prose prose-sm max-w-none wrap-anywhere [&>:first-child]:mt-0 [&>:last-child]:mb-0"
          style={{ borderLeftColor: color }}
        >
          <PlainMarkdown text={body} />
        </div>
      )}
    </div>
  );
});
