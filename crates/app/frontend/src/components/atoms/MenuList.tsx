import { useEffect, useRef, useState, type KeyboardEvent, type MutableRefObject, type ReactNode } from "react";
import { menuItemClass } from "../Dropdown";
import { headerAt, leavesSection } from "../../lib/filterRows";
import { cursorIndex, stepCursor } from "../../lib/menuList";

/** One navigable row. Rows sharing a `section` are a group, headed where it starts. */
export interface MenuItem {
  key: string;
  node: ReactNode;
  /** Shows the ✓ column (multi-select menus keep several selected). */
  selected: boolean;
  /** Called on click, Enter or Tab. Closing (or not) is the caller's choice. */
  onSelect: () => void;
  className?: string;
  title?: string;
  section?: string;
  /** Rule above this row — separates the pinned (selected) block from the rest. */
  divider?: boolean;
  data?: Record<`data-${string}`, string>;
}

/** How a row was picked. */
export type PickHow = "enter" | "tab" | "click";

interface Props {
  /** Rows for `query`; called on every render. */
  items: (query: string) => MenuItem[];
  /** The filter text, owned by whoever has the input. */
  query: string;
  empty: string;
  onClose: () => void;
  /** Called after a row's `onSelect`, from a click or a key. */
  onPick?: (item: MenuItem, how: PickHow) => void;
  /** Whether Tab picks the highlighted row (a menu with a footer of buttons leaves Tab to focus). */
  pickOnTab?: boolean;
  /** Filled with the list's key handler, so an input outside the list can drive it. */
  keyRef?: MutableRefObject<((e: KeyboardEvent) => void) | null>;
  /** The ✓ column; a menu that never selects drops it. */
  checks?: boolean;
  /** A highlight its owner holds, by row key: null draws none. Left out, the list holds its own, the first row at first. */
  active?: string | null;
  /** The pointer or a key moved the held highlight. */
  onActive?: (key: string) => void;
  /** A press on the list never takes focus, so the input driving it keeps it and a row's click lands. */
  keepFocus?: boolean;
  /** Below the list's own cap, in px: the room its menu has. */
  maxHeight?: number;
}

/**
 * A scrolling list of rows driven by an outside query: ↑/↓ move (wrapping), Enter and Tab pick, Esc closes.
 * The highlight follows the row's key, so it survives the list reordering or the query changing.
 */
export default function MenuList({
  items,
  query,
  empty,
  onClose,
  onPick,
  pickOnTab = true,
  keyRef,
  checks = true,
  active,
  onActive,
  keepFocus = false,
  maxHeight,
}: Props) {
  const [ownKey, setOwnKey] = useState<string | null>(null);
  const rows = useRef<(HTMLButtonElement | null)[]>([]);
  const held = active !== undefined;
  const activeKey = held ? active : ownKey;
  const setActiveKey = (k: string) => (held ? onActive?.(k) : setOwnKey(k));

  const list = items(query);
  const keys = list.map((it) => it.key);
  const cursor = held ? keys.indexOf(active ?? "") : cursorIndex(keys, activeKey);

  // A held highlight moves from outside the list (the box's keys): it stays in view.
  useEffect(() => {
    if (held && cursor >= 0) rows.current[cursor]?.scrollIntoView?.({ block: "nearest" });
  }, [held, cursor]);

  const pick = (it: MenuItem, how: PickHow) => {
    it.onSelect();
    onPick?.(it, how);
  };

  const onKey = (e: KeyboardEvent) => {
    // Scrolling happens here, not in an effect on the cursor: selecting reorders the list, and an
    // effect would drag the viewport to the row's new home every time something is toggled.
    const move = (delta: number) => {
      const next = stepCursor(keys, activeKey, delta);
      if (next === null) return;
      setActiveKey(next);
      rows.current[keys.indexOf(next)]?.scrollIntoView({ block: "nearest" });
    };
    if (e.key === "ArrowDown") {
      e.preventDefault();
      move(1);
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      move(-1);
    } else if (e.key === "Enter" || (e.key === "Tab" && pickOnTab)) {
      e.preventDefault();
      if (cursor >= 0) pick(list[cursor], e.key === "Tab" ? "tab" : "enter");
    } else if (e.key === "Escape") {
      e.preventDefault();
      onClose();
    }
  };
  if (keyRef) keyRef.current = onKey;

  return (
    <div
      onKeyDown={(e) => {
        e.stopPropagation();
        onKey(e);
      }}
      onMouseDown={keepFocus ? (e) => e.preventDefault() : undefined}
      className="max-h-64 overflow-y-auto"
      style={maxHeight === undefined ? undefined : { maxHeight }}
    >
      {list.length === 0 && <div className="px-3 py-1.5 text-[11px] text-[var(--color-text-dim)]">{empty}</div>}
      {list.map((it, i) => {
        const header = headerAt(list, i);
        // A rule closes the section above when no header of this row's own already draws one.
        const rule = it.divider || leavesSection(list, i);
        return (
          <div key={it.key}>
            {rule && !header && <div className="my-1 border-t border-[var(--color-border)]" />}
            {header && (
              <div className="mt-1 border-t border-[var(--color-border)] px-3 pt-1.5 pb-0.5 text-[10px] uppercase tracking-wide text-[var(--color-text-dim)]">
                {header}
              </div>
            )}
            <button
              ref={(el) => {
                rows.current[i] = el;
              }}
              role="menuitem"
              title={it.title}
              {...it.data}
              data-active={i === cursor || undefined}
              // The pointer moves the cursor too, so the keyboard highlight and the pointer never disagree; on a move, not
              // on enter, so a list opening under a resting pointer keeps its highlight.
              onMouseMove={() => {
                if (activeKey !== it.key) setActiveKey(it.key);
              }}
              onClick={(e) => {
                e.stopPropagation();
                pick(it, "click");
              }}
              className={`${menuItemClass} flex items-center gap-2 ${it.className ?? ""} ${
                i === cursor ? "bg-[var(--color-surface-hover)]" : ""
              }`}
            >
              {checks && <span className={it.selected ? "" : "opacity-0"}>✓</span>}
              <span className="min-w-0 flex-1 truncate">{it.node}</span>
            </button>
          </div>
        );
      })}
    </div>
  );
}
