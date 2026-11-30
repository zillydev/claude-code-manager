import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { RenderedTurn } from "../types";
import { DEFAULT_MODE, type AppearanceMode } from "../lib/appearance";
import { activeIndexAfterSearch, turnsReindexed } from "../lib/findHandoff";
import { compileMatcher, type FindOpts } from "../lib/findMatcher";
import { compareMatches, modelMatches, revealKey, sameMatches, type FindMatch } from "../lib/findMatches";
import {
  clearHighlights,
  domMatches,
  gutterMarks,
  paintHighlights,
  rerasterize,
  scrollMatchIntoView,
  type GutterMark,
} from "../lib/findPaint";
import { debounce } from "../lib/time";
import { usePersistentState } from "./usePersistentState";

export interface FindOptions extends FindOpts {
  /** Include collapsed tool calls / results / task results (auto-expanding on navigation). */
  tools: boolean;
}

const DEFAULT_OPTS: FindOptions = { caseSensitive: false, wholeWord: false, regex: false, tools: false };
const EMPTY_KEYS: ReadonlySet<string> = new Set();
/** Typing searches once keys stop for this long: a one- or two-letter prefix in a big session matches thousands of spans. */
export const FIND_TYPING_DEBOUNCE_MS = 250;

export interface UseFind {
  open: boolean;
  /** Open (or refocus) the bar. `prefill` non-empty replaces the query; `startTurn`
   *  starts on the first match in that turn instead of the first overall. */
  openBar: (prefill?: string | null, startTurn?: number) => void;
  close: () => void;
  query: string;
  setQuery: (s: string) => void;
  opts: FindOptions;
  setOpts: (o: FindOptions) => void;
  count: number;
  activeIndex: number;
  error: string | null;
  next: () => void;
  prev: () => void;
  /** Jump straight to a 0-based match index (clamped into range). */
  goTo: (index: number) => void;
  /** Bumps on every openBar() so the bar can focus+select its input. */
  focusNonce: number;
  /** Collapsibles forced open for navigation — see revealKey(). */
  revealedKeys: ReadonlySet<string>;
  /** Overview-ruler data: each match's 0..1 position in the scroller. */
  marks: GutterMark[];
}

/**
 * In-session find state. `turns` MUST be the array the transcript renders
 * (mode-filtered) and MUST be referentially stable across renders
 * (useMemo) — the recompute effect keys on it. Visible text is matched off the
 * DOM inside `containerRef`; collapsed tool bodies off the model when
 * `opts.tools` is on. Painting happens in a layout effect AFTER any reveal
 * has committed, so an auto-expanded body is highlighted the frame it appears.
 */
export function useFind(
  containerRef: React.RefObject<HTMLElement | null>,
  turns: RenderedTurn[],
  mode: AppearanceMode = DEFAULT_MODE,
  keptTop?: React.RefObject<boolean>,
): UseFind {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  // Zed-style: the toggles are a user preference, shared across sessions/windows.
  const [opts, setOpts] = usePersistentState<FindOptions>("find.opts", DEFAULT_OPTS);
  const [matches, setMatches] = useState<FindMatch[]>([]);
  const [activeIndex, setActiveIndex] = useState(0);
  const [error, setError] = useState<string | null>(null);
  const [revealedKeys, setRevealedKeys] = useState<ReadonlySet<string>>(EMPTY_KEYS);
  const [focusNonce, setFocusNonce] = useState(0);
  const [marks, setMarks] = useState<GutterMark[]>([]);

  // The query the matches were computed for; typing reaches it through the debounce, everything else at once.
  const [searchedQuery, setSearchedQuery] = useState("");
  const searchedRef = useRef(searchedQuery);
  searchedRef.current = searchedQuery;
  const typed = useMemo(() => debounce(FIND_TYPING_DEBOUNCE_MS, setSearchedQuery), []);
  useEffect(() => typed.cancel, [typed]);
  const searchNow = useCallback(
    (s: string) => {
      typed.cancel();
      setSearchedQuery(s);
    },
    [typed],
  );
  const setTypedQuery = useCallback(
    (s: string) => {
      setQuery(s);
      if (s === "") searchNow(s);
      else typed(s);
    },
    [typed, searchNow],
  );
  // Whether the paint effect last left highlights on screen; clearing them needs a re-raster too.
  const painted = useRef(false);
  // Read by the recompute without keying it on every keystroke.
  const queryRef = useRef(query);
  queryRef.current = query;
  // A start-turn request, applied once to the search that `openBar` began.
  const [startAt, setStartAt] = useState<{ turn: number; n: number } | null>(null);
  const appliedStart = useRef(0);
  const lastSearch = useRef<{ query: string; opts: FindOptions } | null>(null);
  const activeRef = useRef(activeIndex);
  activeRef.current = activeIndex;
  // What the reveal keys were made against: they name turns by index, so a reindex leaves them on other turns.
  const revealedFor = useRef({ turns, mode });
  // The active match a mode switch re-indexed onto while the view kept its top turn (`keptTop`, set by the scroll
  // hook's layout effect earlier in the same commit): the commits that settle the switch onto this match leave the
  // scroll alone.
  const switchedOnto = useRef<FindMatch | null>(null);

  const openBar = useCallback((prefill?: string | null, startTurn?: number) => {
    setOpen(true);
    if (prefill) {
      setQuery(prefill);
      searchNow(prefill);
    }
    if (startTurn !== undefined) setStartAt((prev) => ({ turn: startTurn, n: (prev?.n ?? 0) + 1 }));
    setFocusNonce((n) => n + 1);
  }, [searchNow]);

  // Close keeps the query (reopen shows the last search, selected) but drops
  // everything derived: matches, error, reveals, paint.
  const close = useCallback(() => {
    setOpen(false);
    setMatches((prev) => (prev.length === 0 ? prev : []));
    setError(null);
    setRevealedKeys((prev) => (prev.size === 0 ? prev : EMPTY_KEYS));
    setMarks((prev) => (prev.length === 0 ? prev : []));
    clearHighlights();
  }, []);

  // Switching the tools toggle off collapses what navigation had opened.
  useEffect(() => {
    if (!opts.tools) setRevealedKeys((prev) => (prev.size === 0 ? prev : EMPTY_KEYS));
  }, [opts.tools]);

  // Recompute matches. Layout effect so the DOM for `turns` has committed.
  // Functional setters that bail when unchanged: this keys on `turns`, and an
  // unconditional fresh array here would loop render → effect → setState.
  useLayoutEffect(() => {
    const prior = revealedFor.current;
    revealedFor.current = { turns, mode };
    const reindexed = prior.mode !== mode || turnsReindexed(prior.turns, turns);
    switchedOnto.current = null;
    const resetReveals = (key: string | null) => {
      if (!reindexed) return;
      setRevealedKeys((prev) =>
        key === null ? (prev.size === 0 ? prev : EMPTY_KEYS) : prev.size === 1 && prev.has(key) ? prev : new Set([key]),
      );
    };
    if (!open || searchedQuery === "") {
      resetReveals(null);
      setMatches((prev) => (prev.length === 0 ? prev : []));
      setError(null);
      clearHighlights();
      return;
    }
    const m = compileMatcher(searchedQuery, opts);
    if (!m.ok) {
      resetReveals(null);
      setError(m.error);
      setMatches((prev) => (prev.length === 0 ? prev : []));
      clearHighlights();
      return;
    }
    setError(null);
    const container = containerRef.current;
    const dom = container ? domMatches(container, m.find) : [];
    const model = modelMatches(turns, m.find, mode.toolCalls, opts.tools);
    const all = [...dom, ...model].sort(compareMatches);
    setMatches((prev) => (sameMatches(prev, all) ? prev : all));
    const fresh = lastSearch.current?.query !== searchedQuery || lastSearch.current?.opts !== opts;
    lastSearch.current = { query: searchedQuery, opts };
    // Decided here because a passive effect runs after this one and would reset a requested start;
    // the query check skips a pass that still sees the pre-prefill query.
    let startTurn: number | null = null;
    if (startAt && startAt.n !== appliedStart.current && searchedQuery === queryRef.current) {
      appliedStart.current = startAt.n;
      startTurn = startAt.turn;
    }
    const active = activeIndexAfterSearch(activeRef.current, all, fresh, startTurn);
    if (prior.mode !== mode && keptTop?.current) switchedOnto.current = all[active] ?? null;
    setActiveIndex(active);
    resetReveals(all[active] ? revealKey(all[active]) : null);
  }, [open, searchedQuery, opts, turns, mode, containerRef, startAt, keptTop]);

  // Stepping onto a match inside a collapsed body opens that body.
  useEffect(() => {
    const key = matches[activeIndex] ? revealKey(matches[activeIndex]) : null;
    if (!key) return;
    setRevealedKeys((prev) => (prev.has(key) ? prev : new Set(prev).add(key)));
  }, [matches, activeIndex]);

  // Paint + scroll — after the reveal above has committed (keyed on it). A mode switch repaints too: it can remount
  // the matched segments without changing a match.
  const scrolledFor = useRef<{ matches: FindMatch[]; activeIndex: number; revealedKeys: ReadonlySet<string> } | null>(
    null,
  );
  useLayoutEffect(() => {
    const container = containerRef.current;
    if (!open || !container || matches.length === 0) {
      clearHighlights();
      setMarks((prev) => (prev.length === 0 ? prev : []));
      if (!painted.current || !container) return;
      painted.current = false;
      return rerasterize(container);
    }
    const activeRange = paintHighlights(container, matches, activeIndex);
    // A switch that kept the top turn keeps the viewport where it was; only stepping or a reveal scrolls.
    const last = scrolledFor.current;
    const moved = last?.matches !== matches || last.activeIndex !== activeIndex || last.revealedKeys !== revealedKeys;
    scrolledFor.current = { matches, activeIndex, revealedKeys };
    const switched = switchedOnto.current;
    const active = matches[activeIndex];
    const settlingSwitch = !!switched && !!active && sameMatches([switched], [active]);
    if (moved && !settlingSwitch) {
      switchedOnto.current = null;
      if (activeRange) scrollMatchIntoView(activeRange);
    }
    painted.current = true;
    const cancelReraster = rerasterize(container);
    const next = gutterMarks(container, matches, activeIndex);
    setMarks((prev) =>
      prev.length === next.length &&
      prev.every((m, i) => m.top === next[i].top && m.active === next[i].active)
        ? prev
        : next,
    );
    return cancelReraster;
  }, [open, matches, activeIndex, revealedKeys, mode, containerRef]);

  // Enter or ⌘G before the debounce fires searches the typed query instead of stepping the stale matches.
  const flushTyped = useCallback(() => {
    if (queryRef.current === searchedRef.current) return false;
    searchNow(queryRef.current);
    return true;
  }, [searchNow]);
  const next = useCallback(() => {
    if (flushTyped()) return;
    setActiveIndex((i) => (matches.length === 0 ? 0 : (i + 1) % matches.length));
  }, [matches.length, flushTyped]);
  const prev = useCallback(() => {
    if (flushTyped()) return;
    setActiveIndex((i) => (matches.length === 0 ? 0 : (i - 1 + matches.length) % matches.length));
  }, [matches.length, flushTyped]);
  const goTo = useCallback(
    (index: number) => {
      setActiveIndex(matches.length === 0 ? 0 : Math.max(0, Math.min(index, matches.length - 1)));
    },
    [matches.length],
  );

  // ⌘G / ⌘⇧G step matches while the bar is open, wherever focus is.
  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (!(e.metaKey || e.ctrlKey) || e.altKey || e.key.toLowerCase() !== "g") return;
      e.preventDefault();
      e.stopPropagation();
      if (e.shiftKey) prev();
      else next();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [open, next, prev]);

  return {
    open,
    openBar,
    close,
    query,
    setQuery: setTypedQuery,
    opts,
    setOpts,
    count: matches.length,
    activeIndex,
    error,
    next,
    prev,
    goTo,
    focusNonce,
    revealedKeys,
    marks,
  };
}
