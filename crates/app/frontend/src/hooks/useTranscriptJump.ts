import { useCallback, useEffect, useRef, useState } from "react";
import type { RenderedTurn } from "../types";
import { locateJump, turnUuids, type JumpTarget } from "../lib/jumpTarget";
import { isMarkStepKey, stepTarget, type Mark } from "../lib/sessionMarks";
import { seedQuery } from "../lib/findHandoff";
import { after } from "../lib/time";
import type { FindOptions } from "./useFind";
import type { TranscriptScroll } from "./useTranscriptScroll";

/**
 * Jumps to a message of the open session: scroll to and flash it, say why it can't be shown when it can't, land it
 * once a hidden view is shown, and step between marks with ⌘] / ⌘[. Called after `useTranscriptScroll`, whose landing
 * effect a jump here outranks.
 */
export function useTranscriptJump({
  sessionId,
  turns,
  visibleTurns,
  scrollToMessage,
  visible,
  hasLane,
  marks,
  onJumpToMessage,
  findOpts,
  findOpenBar,
  scroll,
}: {
  sessionId: string;
  turns: RenderedTurn[];
  visibleTurns: RenderedTurn[];
  scrollToMessage?: { uuid: string; n: number; term?: string } | null;
  visible: boolean;
  hasLane: boolean;
  marks: Mark[];
  onJumpToMessage?: (uuid: string) => void;
  findOpts: FindOptions;
  findOpenBar: (prefill?: string | null, startTurn?: number) => void;
  scroll: TranscriptScroll;
}) {
  const { turnsRef, atBottomRef, held, lastStep, restoreRef, jumpPending, scrollKeyRef, turnLists } = scroll;
  const { toBottom, holdJump, syncEdges, restorePosition } = scroll;
  // Why a jump landed nowhere, when it does. Cleared by the next one.
  const [jumpMiss, setJumpMiss] = useState<JumpTarget | null>(null);
  // Bumped to re-run the jump after leaving a hiding mode or once a hidden view is shown, without re-firing it on
  // every live-tail turn (which depending on the turn lists directly would).
  const [rejump, setRejump] = useState(0);
  // ⌘] / ⌘[: the message a step jumped to, until it lands.
  const stepLanding = useRef<string | null>(null);
  // Read at jump time; keying the jump on the toggles would re-fire it on every toggle.
  const findOptsRef = useRef(findOpts);
  findOptsRef.current = findOpts;

  // One flash at a time: a jump back to a message flashed moments ago would otherwise be cut short by the
  // earlier flash's timer.
  const flashRef = useRef<{ el: HTMLElement; cancel: () => void } | null>(null);
  const flash = useCallback((el: HTMLElement) => {
    const ring = ["ring-2", "ring-[var(--color-accent)]", "rounded"];
    const prev = flashRef.current;
    if (prev) {
      prev.cancel();
      prev.el.classList.remove(...ring);
    }
    el.classList.add(...ring);
    flashRef.current = {
      el,
      cancel: after(1600, () => {
        el.classList.remove(...ring);
        flashRef.current = null;
      }),
    };
  }, []);
  useEffect(() => () => flashRef.current?.cancel(), []);

  // A notice about the previous session's jump has nothing to say about this one. Declared before the jump
  // effect, which runs after it in the same commit and may set the new session's notice.
  useEffect(() => setJumpMiss(null), [sessionId]);

  // Scroll to + flash a specific message (e.g. a fork point opened from the
  // lineage tree). Keyed on the message too, so it also fires when the target is
  // the already-open session. Matches against the turn's full uuid list, so a
  // branch point that is a merged-away assistant event still resolves to its
  // (merged) turn. The view is held on it while late content lays out (`held`).
  useEffect(() => {
    if (!scrollToMessage) return;
    // Ask the turn data first: a querySelector miss can't tell "this session
    // never shows that message" from "it hasn't laid out yet", and silently
    // doing nothing is exactly what a dead search result looked like.
    const where = locateJump(
      scrollToMessage.uuid,
      turnLists.current.all,
      turnLists.current.visible,
    );
    if (where !== "visible") {
      setJumpMiss(where);
      return;
    }
    setJumpMiss(null);
    // A jump that lands outranks a remembered position still waiting to be put back.
    restoreRef.current = null;
    held.current = null;
    jumpPending.current = !scrollKeyRef.current.visible;
    if (jumpPending.current) return;
    // Match the turn that COVERS this message uuid — `~=` matches one token
    // in the space-separated uuid list, so a merged assistant turn is found
    // by any of its constituent event uuids, not just head/fork.
    const el = turnsRef.current?.querySelector<HTMLElement>(`[data-msg-uuids~="${scrollToMessage.uuid}"]`);
    if (!el) return;
    const step = stepLanding.current === scrollToMessage.uuid;
    stepLanding.current = null;
    holdJump({ el, top: 0, step });
    syncEdges();
    flash(el);
    // A find result carries its search: open the bar on it, starting inside this message. The bar's scroll owns
    // the view from there, so the jump lets go.
    const { term, uuid } = scrollToMessage;
    if (term) {
      held.current = null;
      const turn = turnLists.current.visible.findIndex((t) => turnUuids(t).includes(uuid));
      findOpenBar(seedQuery(term, findOptsRef.current), turn >= 0 ? turn : undefined);
    }
  }, [sessionId, scrollToMessage?.uuid, scrollToMessage?.n, rejump, syncEdges, findOpenBar, flash]);

  // A jump that landed nowhere can become possible later: showing a rewound
  // branch re-renders the session under the SAME id, so neither the request nor
  // `sessionId` changes and the effect above would never re-run. Gated on a
  // miss being on screen, so the live tail's constant new turn arrays cost
  // nothing — and the effect above clears `jumpMiss`, so this settles at once.
  useEffect(() => {
    if (!scrollToMessage || !jumpMiss) return;
    if (locateJump(scrollToMessage.uuid, turns, visibleTurns) === "visible") {
      setRejump((r) => r + 1);
    }
  }, [turns, visibleTurns, scrollToMessage, jumpMiss]);

  // When this tab becomes visible again, make a jump or put back a position that couldn't be while hidden, or restore
  // the bottom if we were pinned there: display:none can drift the scroll position, and live turns may have
  // arrived while the pane was hidden (so the old bottom is no longer the bottom).
  useEffect(() => {
    if (!visible) return;
    if (jumpPending.current) {
      setRejump((r) => r + 1);
      return;
    }
    if (restoreRef.current) {
      restorePosition();
      return;
    }
    if (atBottomRef.current) toBottom();
    syncEdges();
  }, [visible, restorePosition, syncEdges]);

  useEffect(() => {
    lastStep.current = null;
    stepLanding.current = null;
  }, [sessionId]);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const dir = isMarkStepKey(e);
      if (!dir || !visible || !hasLane) return;
      const t = e.target as HTMLElement | null;
      if (t && (t.tagName === "INPUT" || t.tagName === "TEXTAREA" || t.isContentEditable)) return;
      e.preventDefault();
      const scroller = turnsRef.current;
      if (!scroller) return;
      const steps = marks.filter((m) => !m.hidden);
      const contentTop = scroller.getBoundingClientRect().top - scroller.scrollTop;
      const tops = steps.map((m) => {
        const el = scroller.querySelector<HTMLElement>(`[data-msg-uuids~="${m.uuid}"]`);
        return el ? el.getBoundingClientRect().top - contentTop : Infinity;
      });
      const index = stepTarget(tops, scroller.scrollTop, dir, lastStep.current);
      if (index === null) return;
      // The jump records where it leaves the view (`holdJump`).
      lastStep.current = { index, scrollTop: NaN };
      stepLanding.current = steps[index].target;
      onJumpToMessage?.(steps[index].target);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [visible, hasLane, marks, onJumpToMessage]);

  return { jumpMiss, setJumpMiss, setRejump };
}
