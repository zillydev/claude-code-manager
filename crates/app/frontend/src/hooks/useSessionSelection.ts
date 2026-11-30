import { useEffect, useRef, useState, type RefObject } from "react";
import type { SessionSummary } from "../types";
import { useEscape } from "../lib/escStack";
import { extendTo, nearestSurvivor, noSelection, pruneTo, toggleRow, type Selection } from "../lib/selection";

/** Rows picked with ⌘/⇧-click in the sidebar list, and deleting them together. */
export function useSessionSelection(
  sorted: SessionSummary[],
  sortedIds: string[],
  activeId: string | null,
  listRef: RefObject<HTMLDivElement | null>,
  onDelete: (sessions: SessionSummary[]) => void | Promise<void>,
) {
  // Rows picked with ⌘/⇧-click, for acting on several at once; the first click starts from the open session.
  const [selection, setSelection] = useState<Selection>(noSelection);
  // Esc clears a pick from wherever the keyboard is: a ⌘/⇧-click leaves focus where it was.
  useEscape(() => setSelection(noSelection), selection.ids.size > 0);
  // Two-step, like a row's Delete: the bar's first click arms it.
  const [confirmBulk, setConfirmBulk] = useState(false);
  const [bulkDeleting, setBulkDeleting] = useState(false);
  // Where the pick began, and the order the list had when its rows were deleted: deleting a run you scrolled
  // down to would otherwise leave the list wherever the last click was.
  const pickStart = useRef<string | null>(null);
  const scrollBackTo = useRef<{ before: string[]; startId: string } | null>(null);

  // The pick starts from the open session only while it's in the list: a hidden one can't be deleted unseen.
  const openShown = activeId !== null && sortedIds.includes(activeId) ? activeId : null;
  useEffect(() => {
    setSelection((sel) => pruneTo(sel, sortedIds));
  }, [sortedIds]);
  useEffect(() => {
    setConfirmBulk(false);
  }, [selection]);
  // Runs on the first list the delete produced, so the rows are gone and the target is in the document.
  useEffect(() => {
    const back = scrollBackTo.current;
    if (!back) return;
    scrollBackTo.current = null;
    const target = nearestSurvivor(back.before, back.startId, sortedIds);
    if (target) {
      listRef.current
        ?.querySelector<HTMLElement>(`[data-session-id="${target}"]`)
        ?.scrollIntoView({ block: "center" });
    }
  }, [sortedIds]);
  const picks = sorted.filter((s) => selection.ids.has(s.id));
  // No clearing afterwards: deleted rows leave the list and pruning drops them, while a cancelled
  // "Claude is still working" prompt keeps the selection it was asked about.
  const deletePicks = async () => {
    if (pickStart.current) scrollBackTo.current = { before: sortedIds, startId: pickStart.current };
    setBulkDeleting(true);
    try {
      await onDelete(picks);
    } finally {
      setBulkDeleting(false);
    }
  };

  /** ⌘-click toggles one row; ⇧-click extends the pick to it. */
  const pick = (id: string, toggle: boolean) => {
    if (selection.ids.size === 0) pickStart.current = openShown ?? id;
    setSelection((sel) =>
      toggle ? toggleRow(sel, id, openShown) : extendTo(sel, id, sortedIds, openShown),
    );
  };
  const clear = () => setSelection(noSelection);

  return { selection, picks, pick, clear, confirmBulk, setConfirmBulk, bulkDeleting, deletePicks };
}

export type SessionSelection = ReturnType<typeof useSessionSelection>;
