import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Flag, GitFork, Undo2 } from "lucide-react";
import { mergeTicks, tickFraction, type Mark } from "../lib/sessionMarks";

/** The lane's width, beside the scrollbar track. Fixed: it does not follow the density scale. */
export const LANE_PX = 12;
const TICK_PX = 10;

/**
 * One tick per marked message, beside the scrollbar, at the message's height in the transcript. Positions are
 * measured here, not on scroll (scrolling moves the view, not the messages), but on anything that moves messages.
 */
export default function MarkLane({
  scrollerRef,
  marks,
  titles,
  contentKey,
  visible,
  dimmed,
  onActivate,
}: {
  scrollerRef: React.RefObject<HTMLElement | null>;
  marks: Mark[];
  /** Tooltip and accessible label per mark, in the same order. */
  titles: string[];
  contentKey: unknown;
  visible: boolean;
  dimmed: boolean;
  onActivate: (mark: Mark) => void;
}) {
  const laneRef = useRef<HTMLDivElement>(null);
  const [tops, setTops] = useState<(number | null)[]>([]);
  const marksRef = useRef(marks);
  marksRef.current = marks;
  const measuredHeight = useRef(-1);
  const raf = useRef(0);

  const measure = useCallback(() => {
    cancelAnimationFrame(raf.current);
    raf.current = requestAnimationFrame(() => {
      const scroller = scrollerRef.current;
      const lane = laneRef.current;
      // A hidden pane has no size: every tick would gather at the top.
      if (!scroller || !lane || scroller.clientHeight === 0) return;
      const contentTop = scroller.getBoundingClientRect().top - scroller.scrollTop;
      const height = scroller.scrollHeight;
      const laneH = lane.clientHeight;
      measuredHeight.current = height;
      setTops(
        marksRef.current.map((m) => {
          const el = scroller.querySelector<HTMLElement>(`[data-msg-uuids~="${m.uuid}"]`);
          if (!el) return null;
          const y = tickFraction(el.getBoundingClientRect().top - contentTop, height) * laneH;
          return Math.min(y, laneH - TICK_PX);
        }),
      );
    });
  }, [scrollerRef]);

  const markKey = marks.map((m) => `${m.target}${m.hidden ? "h" : ""}`).join(" ");
  useEffect(() => {
    if (visible) measure();
  }, [markKey, contentKey, visible, measure]);

  useEffect(() => {
    const scroller = scrollerRef.current;
    if (!scroller) return;
    const ro = new ResizeObserver(measure);
    ro.observe(scroller);
    // Expanding or collapsing a tool result moves everything below it.
    let clickRaf = 0;
    const onClick = () => {
      cancelAnimationFrame(clickRaf);
      clickRaf = requestAnimationFrame(measure);
    };
    scroller.addEventListener("click", onClick);
    // Content can grow with no event at all, as when an image finishes loading.
    const iv = setInterval(() => {
      if (scroller.clientHeight > 0 && scroller.scrollHeight !== measuredHeight.current) measure();
    }, 1000);
    return () => {
      ro.disconnect();
      scroller.removeEventListener("click", onClick);
      cancelAnimationFrame(clickRaf);
      cancelAnimationFrame(raf.current);
      clearInterval(iv);
    };
  }, [scrollerRef, measure]);

  const groups = useMemo(() => {
    const placed = marks.map((_, i) => ({ i, top: tops[i] })).filter((p): p is { i: number; top: number } => p.top != null);
    placed.sort((a, b) => a.top - b.top);
    return mergeTicks(
      placed.map((p) => p.top),
      TICK_PX + 2,
    ).map((g) => ({ top: placed[g[0]].top, members: g.map((k) => placed[k].i) }));
  }, [marks, tops]);

  return (
    <div
      ref={laneRef}
      className="absolute inset-y-2 z-[var(--z-lane)] pointer-events-none transition-opacity"
      style={{ right: LANE_PX, width: LANE_PX, opacity: dimmed ? 0.45 : 1 }}
    >
      {groups.map(({ top, members }) => {
        const group = members.map((i) => marks[i]);
        const title = members.map((i) => titles[i]).join("\n");
        const first = group.find((m) => !m.hidden) ?? group[0];
        return (
          <button
            key={members.map((i) => marks[i].target).join(" ")}
            title={title}
            aria-label={title}
            onClick={() => onActivate(first)}
            className="absolute left-px flex items-center justify-center rounded-sm pointer-events-auto cursor-pointer hover:brightness-125"
            style={{
              top,
              width: TICK_PX,
              height: TICK_PX,
              ...tickLook(group),
            }}
          >
            {tickIcon(group)}
          </button>
        );
      })}
    </div>
  );
}

function tickLook(group: Mark[]): React.CSSProperties {
  const dashed = group.every((m) => m.hidden) ? { outline: "1px dashed currentColor", outlineOffset: 0 } : {};
  if (group.length > 1) {
    return { backgroundColor: "var(--color-accent)", color: "var(--color-bg)", ...dashed };
  }
  const m = group[0];
  const color = m.forks.length ? "var(--color-accent)" : m.bookmarked ? "var(--color-assistant)" : "var(--color-text-dim)";
  return { color, ...dashed };
}

function tickIcon(group: Mark[]) {
  if (group.length > 1) {
    return <span className="text-[8px] font-bold leading-none">{group.length > 9 ? "9+" : group.length}</span>;
  }
  const m = group[0];
  if (m.forks.length) {
    return (
      <span className="relative flex">
        <GitFork size={TICK_PX} strokeWidth={2.25} />
        {m.bookmarked && (
          <span className="absolute -right-0.5 -top-0.5 h-[4px] w-[4px] rounded-full bg-[var(--color-assistant)]" />
        )}
      </span>
    );
  }
  if (m.bookmarked) return <Flag size={TICK_PX} strokeWidth={2.25} />;
  return <Undo2 size={TICK_PX} strokeWidth={2.25} />;
}
