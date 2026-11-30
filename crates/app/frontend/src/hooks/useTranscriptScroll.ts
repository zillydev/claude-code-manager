import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import type { RenderedTurn } from "../types";
import { isNearBottom, pinnedAfterScroll } from "../lib/scroll";
import { loadPosition, pickAnchor, savePosition, type ScrollAnchor } from "../lib/scrollMemory";
import type { AppearanceMode } from "../lib/appearance";
import { locateJump, openLanding } from "../lib/jumpTarget";
import { debounce } from "../lib/time";

type PendingSave = { id: string; anchor: ScrollAnchor | null };
/** A jump's message, where the jump left the view, and whether a ⌘]/⌘[ step made it. */
export type HeldJump = { el: HTMLElement; top: number; step: boolean };
/** A turn kept at the top of the view (a restored position, a re-wrap) and where that left the view. */
type HeldAnchor = ScrollAnchor & { top: number };

function writeSave(pending: { current: PendingSave | null }) {
  const p = pending.current;
  pending.current = null;
  if (p) savePosition(p.id, p.anchor);
}

/**
 * The transcript scroller's position: following the live tail while pinned to the bottom, holding a jump's message
 * while late content lays out, keeping the top turn put across a re-wrap, and remembering where each session was left.
 */
export function useTranscriptScroll({
  sessionId,
  viewingBranch,
  visible,
  turns,
  visibleTurns,
  mode,
  hasLane,
  scrollToMessage,
}: {
  sessionId: string;
  viewingBranch: boolean;
  visible: boolean;
  turns: RenderedTurn[];
  visibleTurns: RenderedTurn[];
  mode: AppearanceMode;
  hasLane: boolean;
  scrollToMessage?: { uuid: string; n: number } | null;
}) {
  const bottomRef = useRef<HTMLDivElement>(null);
  const contentRef = useRef<HTMLDivElement>(null);
  const turnsRef = useRef<HTMLDivElement>(null);
  // Tail-follow state: whether the user is currently pinned to the bottom.
  // Read from scroll events (the user's last position) rather than measured
  // after a turn is appended — appended content grows scrollHeight without
  // firing a scroll, so a post-append measurement would misreport "at bottom".
  const atBottomRef = useRef(true);
  // The same fact in a form that renders. The ref is what effects and the scroll
  // listener read synchronously (that listener is attached once and must not
  // re-subscribe on every change); the state is what shows/hides the jump
  // button. `setPinned` is the ONLY writer of either, so they cannot drift.
  const [atBottom, setAtBottom] = useState(true);
  // Mirror flag for the ↑ button (true while the viewport is at the top).
  const [atTop, setAtTop] = useState(true);
  const setPinned = useCallback((v: boolean) => {
    atBottomRef.current = v;
    setAtBottom(v); // same value ⇒ React bails, so scrolling costs no re-render
  }, []);
  // Set by the reader's own scrolling (wheel, keys, the scrollbar) and cleared by each follow, so a follow's
  // own scroll events are never read as the reader leaving the bottom.
  const userScrollRef = useRef(false);
  // What the view is kept on while late content (an image decoding, a clamped body measuring itself) lays out: a
  // jump's message, or the top turn a restore or re-wrap put back. Any other move of the view lets go of it.
  const held = useRef<HeldJump | HeldAnchor | null>(null);
  // ⌘] / ⌘[: the last step and where it left the view, for stepTarget.
  const lastStep = useRef<{ index: number; scrollTop: number } | null>(null);
  const toBottom = useCallback((opts?: ScrollIntoViewOptions) => {
    userScrollRef.current = false;
    held.current = null;
    bottomRef.current?.scrollIntoView(opts);
  }, []);
  // Short messages centre; a message taller than ~80% of the viewport aligns its TOP just under the header
  // instead — centring a huge turn lands the viewport in its middle, which reads as a random spot.
  const holdJump = useCallback((jump: HeldJump) => {
    const scroller = turnsRef.current;
    if (!scroller || !jump.el.isConnected) {
      held.current = null;
      return;
    }
    const { el } = jump;
    if (el.getBoundingClientRect().height > scroller.clientHeight * 0.8) {
      const elTop = el.getBoundingClientRect().top;
      const scrollerTop = scroller.getBoundingClientRect().top;
      scroller.scrollTop += elTop - scrollerTop - 16; // 16px breathing room
    } else {
      el.scrollIntoView({ block: "center" });
    }
    const top = scroller.scrollTop;
    held.current = { ...jump, top };
    if (jump.step && lastStep.current) lastStep.current = { index: lastStep.current.index, scrollTop: top };
  }, []);
  // Put a turn back at the top of the view, `offset` px into it, and keep it there; false when it is no longer drawn.
  const holdAnchor = useCallback((anchor: ScrollAnchor) => {
    const scroller = turnsRef.current;
    const el = scroller?.querySelector<HTMLElement>(`[data-msg-uuids~="${anchor.uuid}"]`);
    if (!scroller || !el) {
      held.current = null;
      return false;
    }
    scroller.scrollTop += el.getBoundingClientRect().top - scroller.getBoundingClientRect().top + anchor.offset;
    held.current = { uuid: anchor.uuid, offset: anchor.offset, top: scroller.scrollTop };
    return true;
  }, []);
  // Both buttons' state from where the view sits. A programmatic scroll that moves nothing (a session that fits the
  // viewport) fires no scroll event, so whoever scrolls calls this rather than presetting the state; only a scroll
  // event (`afterScroll`) leaves the pin to the reader. A hidden view is sizeless and would read as the bottom.
  const syncEdges = useCallback(
    (afterScroll = false) => {
      const scroller = turnsRef.current;
      if (!scroller || scroller.clientHeight === 0) return;
      const near = isNearBottom(scroller);
      setPinned(afterScroll ? pinnedAfterScroll(atBottomRef.current, near, userScrollRef.current) : near);
      setAtTop(scroller.scrollTop < 4); // same-value sets bail in React
    },
    [setPinned],
  );
  // Re-pins as well as scrolls: the point of the button is to resume following
  // the live tail, not just to move the viewport once.
  const jumpToLatest = useCallback(() => {
    setPinned(true);
    toBottom({ behavior: "smooth" });
  }, [setPinned]);
  // Unpins via the scroll listener (top ≠ following the tail).
  const jumpToTop = useCallback(() => {
    userScrollRef.current = true;
    held.current = null;
    turnsRef.current?.scrollTo({ top: 0, behavior: "smooth" });
  }, []);
  const prevSessionId = useRef<string | null>(null);
  // A remembered position waiting to be put back once the view can be measured, which it can't while hidden.
  const restoreRef = useRef<ScrollAnchor | null>(null);
  // A jump asked for while hidden, which lands once the view is shown.
  const jumpPending = useRef(false);
  // The latest position measured while scrolling, written once scrolling settles, on switching away, or on unmount.
  const pendingSave = useRef<PendingSave | null>(null);
  const scrollKeyRef = useRef({ id: sessionId, branch: viewingBranch, visible });
  scrollKeyRef.current = { id: sessionId, branch: viewingBranch, visible };
  const [saveSoon] = useState(() => debounce(250, () => writeSave(pendingSave)));
  const flushSave = useCallback(() => {
    saveSoon.cancel();
    writeSave(pendingSave);
  }, [saveSoon]);
  // Put a remembered position back; a message no longer drawn falls back to the latest. Bodies that measure
  // themselves in their own effects re-render after this runs, so the position is held through them.
  const restorePosition = useCallback(() => {
    const anchor = restoreRef.current;
    restoreRef.current = null;
    if (!anchor || !turnsRef.current) return;
    if (!holdAnchor(anchor)) {
      setPinned(true);
      toBottom();
      return;
    }
    syncEdges();
  }, [setPinned, syncEdges, holdAnchor]);

  // A mode switch or the lane coming and going re-wraps every message; the top turn stays put. Measured during the
  // render that changes it, while the DOM still shows the old layout, and put back once the new one has laid out.
  const shownLayout = useRef({ mode, hasLane });
  const layoutAnchor = useRef<ScrollAnchor | null>(null);
  if (shownLayout.current.mode !== mode || shownLayout.current.hasLane !== hasLane) {
    shownLayout.current = { mode, hasLane };
    layoutAnchor.current = !atBottomRef.current && turnsRef.current ? viewAnchor(turnsRef.current) : null;
  }
  // Whether the last re-wrap kept the top turn; when the new mode hides that turn, find brings its re-indexed match
  // into view (a reader pinned to the bottom stays pinned). Read by useFind's layout effects in the same commit.
  const keptTop = useRef(false);
  // Put back before paint, so the shift never shows, and held: a clamped body re-measures itself after this runs.
  useLayoutEffect(() => {
    const anchor = layoutAnchor.current;
    layoutAnchor.current = null;
    keptTop.current = !!anchor && holdAnchor(anchor);
  }, [mode, hasLane, holdAnchor]);
  const turnLists = useRef({ all: turns, visible: visibleTurns });
  turnLists.current = { all: turns, visible: visibleTurns };

  // Track whether the user is pinned to the bottom, so live-tail appends only
  // follow when they already are. Programmatic scrolls fire this too, keeping
  // the flag accurate.
  useEffect(() => {
    const container = turnsRef.current;
    if (!container) return;
    const onScroll = () => {
      syncEdges(true);
      const h = held.current;
      if (h && Math.abs(container.scrollTop - h.top) > 1) held.current = null;
      // Scroll events fire once a frame however fast the view moves. Not measured in a branch view (its position
      // isn't the session's), while a restore is pending, or while hidden, where a sizeless view would read as the bottom.
      const { id, branch } = scrollKeyRef.current;
      if (branch || restoreRef.current || container.clientHeight === 0) return;
      pendingSave.current = { id, anchor: isNearBottom(container) ? null : viewAnchor(container) };
      saveSoon();
    };
    container.addEventListener("scroll", onScroll, { passive: true });
    // The wrapper also holds the custom scrollbar, whose drag scrolls the container from outside it.
    const area = container.parentElement ?? container;
    const byUser = () => {
      userScrollRef.current = true;
      held.current = null;
    };
    const gestures = ["wheel", "pointerdown", "keydown"] as const;
    for (const g of gestures) area.addEventListener(g, byUser, { passive: true, capture: true });
    window.addEventListener("pagehide", flushSave);
    return () => {
      container.removeEventListener("scroll", onScroll);
      for (const g of gestures) area.removeEventListener(g, byUser, { capture: true });
      window.removeEventListener("pagehide", flushSave);
      flushSave();
    };
  }, [syncEdges, flushSave, saveSoon]);

  // A streaming reply grows the turns and the composer's cards shrink the viewport, neither of which scrolls: a
  // reader pinned to the bottom is kept there. A held view follows only its content laying out (an image decoding, a
  // re-wrap); a viewport resize leaves the view's top where it is.
  useEffect(() => {
    const scroller = turnsRef.current;
    const content = contentRef.current;
    if (!scroller) return;
    const settled = () => !restoreRef.current && scroller.clientHeight > 0;
    const viewport = new ResizeObserver(() => {
      if (settled() && atBottomRef.current) toBottom();
    });
    const relayout = new ResizeObserver(() => {
      if (!settled()) return;
      const h = held.current;
      if (atBottomRef.current) toBottom();
      else if (h && "el" in h) holdJump(h);
      else if (h) holdAnchor(h);
    });
    viewport.observe(scroller);
    if (content) relayout.observe(content);
    return () => {
      viewport.disconnect();
      relayout.disconnect();
    };
  }, []);

  // Switching sessions writes the one being left before the new one's scrolling can replace it.
  useEffect(() => flushSave, [sessionId, flushSave]);

  // On opening/switching a session, land where `openLanding` says; a jump this view can show is left to the jump
  // effect (`useTranscriptJump`). When the rendered set changes within the same session — a live-tail turn, or a
  // mode/find toggle that reshapes height — re-pin to the bottom if we were there (otherwise a toggle leaves
  // scrollTop pointing at now-different content).
  useEffect(() => {
    const isNewSession = prevSessionId.current !== sessionId;
    prevSessionId.current = sessionId;
    if (isNewSession) {
      restoreRef.current = null;
      held.current = null;
      jumpPending.current = false;
      const { all, visible: shown } = turnLists.current;
      const jump = scrollToMessage ? locateJump(scrollToMessage.uuid, all, shown) : null;
      const saved = scrollKeyRef.current.branch ? null : loadPosition(sessionId);
      const landing = openLanding(jump, saved !== null);
      if (landing === "remembered") {
        setPinned(false);
        restoreRef.current = saved;
        if (scrollKeyRef.current.visible) restorePosition();
      } else {
        if (landing === "latest") {
          setPinned(true);
          toBottom();
        }
        // Measured, not preset: the scroll-to-message effect re-measures where it lands.
        syncEdges();
      }
    } else if (atBottomRef.current) {
      toBottom({ behavior: "smooth" });
    }
  }, [sessionId, visibleTurns.length, scrollToMessage?.n, setPinned, syncEdges, restorePosition]);

  return {
    turnsRef,
    contentRef,
    bottomRef,
    atBottom,
    atTop,
    atBottomRef,
    held,
    keptTop,
    lastStep,
    restoreRef,
    jumpPending,
    scrollKeyRef,
    turnLists,
    toBottom,
    holdJump,
    syncEdges,
    restorePosition,
    jumpToLatest,
    jumpToTop,
  };
}

export type TranscriptScroll = ReturnType<typeof useTranscriptScroll>;

/** The scroller's view as the turn at its top edge and how far into it the view starts. */
function viewAnchor(scroller: HTMLElement): ScrollAnchor | null {
  const turns = scroller.querySelectorAll<HTMLElement>("[data-msg-uuids]");
  return pickAnchor(
    turns.length,
    (i) => {
      const r = turns[i].getBoundingClientRect();
      return { uuid: turns[i].dataset.msgUuids!.split(" ")[0], top: r.top, bottom: r.bottom };
    },
    scroller.getBoundingClientRect().top,
  );
}
