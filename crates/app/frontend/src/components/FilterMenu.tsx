import { useEffect, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import MenuList, { type MenuItem } from "./atoms/MenuList";

export type { MenuItem };

interface Props {
  /** Rows for the current query; called on every keystroke. */
  items: (query: string) => MenuItem[];
  /** Shown when `items` comes back empty. */
  empty: string;
  close: () => void;
  /** Omit the search box for short fixed lists (arrow keys still work). */
  search?: { placeholder: string };
  /** Actions below the list — not part of arrow navigation. */
  footer?: ReactNode;
}

/**
 * A dropdown body with type-to-filter over a `MenuList`: ↑/↓ move (wrapping), Enter picks, Esc closes.
 *
 * Keydown stops here so the app's ⌘ shortcuts don't fire while typing a filter; Esc reaches the Dropdown's
 * own handler first, through the Esc stack.
 */
export default function FilterMenu({ items, empty, close, search, footer }: Props) {
  const [query, setQuery] = useState("");
  const inputRef = useRef<HTMLInputElement>(null);
  const boxRef = useRef<HTMLDivElement>(null);
  const keys = useRef<((e: KeyboardEvent) => void) | null>(null);

  // The menu mounts only while open, so mount === open: take focus so the
  // arrow keys work without a click first.
  useEffect(() => {
    (search ? inputRef.current : boxRef.current)?.focus();
  }, [search]);

  return (
    <div
      ref={boxRef}
      tabIndex={-1}
      onKeyDown={(e) => {
        e.stopPropagation();
        keys.current?.(e);
      }}
      className="outline-none"
    >
      {search && (
        <div className="p-1.5 border-b border-[var(--color-border)]">
          <input
            ref={inputRef}
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder={search.placeholder}
            spellCheck={false}
            className="w-full bg-[var(--color-bg)] text-[var(--color-text)] text-xs px-2 py-1 rounded border border-[var(--color-border)] outline-none focus:border-[var(--color-accent)]"
          />
        </div>
      )}
      {/* Keyed by the query so typing returns the highlight to the first row. */}
      <MenuList key={query} items={items} query={query} empty={empty} onClose={close} pickOnTab={false} keyRef={keys} />
      {footer}
    </div>
  );
}
