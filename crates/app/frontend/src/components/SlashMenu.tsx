import { useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode, type RefObject } from "react";
import MenuList, { type MenuItem } from "./atoms/MenuList";
import { closeMenu, openKind, openMenu, useOpenMenu, type MenuKey } from "../lib/dockMenu";
import { drafts } from "../lib/drafts";
import { useEscape } from "../lib/escStack";
import { firstHighlight, ghost, menuQuery, menuRows, rank, withCommand, type CommandList, type CommandRow, type Ranked } from "../lib/slash";
import type { ComposerHandle } from "../hooks/useDock";

// The `/` menu: what Claude runs here, filtered by the first word in the box; Enter runs a row, Tab completes it.

/** A highlight the user moved, for the query it was moved in. */
type Moved = { query: string; name: string } | null;

/** The highlighted row: the one the user moved to while it is listed for the same query, else the first highlight. */
export function activeRow(ranked: Ranked[], query: string, moved: Moved): string | null {
  if (moved && moved.query === query && ranked.some((r) => r.row.name === moved.name)) return moved.name;
  return firstHighlight(ranked, query);
}

/** ↑/↓ from `active`, wrapping; from none, ↓ takes the first row and ↑ the last. */
export function stepRow(names: string[], active: string | null, down: boolean): string | null {
  const n = names.length;
  if (n === 0) return null;
  const i = active === null ? -1 : names.indexOf(active);
  if (i < 0) return names[down ? 0 : n - 1];
  return names[(i + (down ? 1 : n - 1)) % n];
}

/** The end of the box's first word. */
const firstWordEnd = (text: string) => {
  const i = text.search(/\s/);
  return i < 0 ? text.length : i;
};

export interface SlashDeps {
  draftKey: string;
  taRef: RefObject<HTMLTextAreaElement | null>;
  commands: CommandList | null;
  composer: ComposerHandle;
  /** The box's text, as drawn. */
  text: string;
  /** A question or permission waits: the box answers it, so no menu opens. */
  answering: boolean;
  /** Read at a pick: ⌃Enter sends now only while Claude works. */
  running: () => boolean;
}

/** The `/` menu's part of the dock: what an edit of the box does, the menu to draw in the `menu` slot, and the ghost. */
export function useSlashMenu(d: SlashDeps): { onEdit: (text: string, caret: number) => void; menu: ReactNode; ghost: string | null } {
  const live = useRef(d);
  live.current = d;
  const rows = useMemo(() => (d.commands ? menuRows(d.commands) : []), [d.commands]);
  const rowsRef = useRef<CommandRow[]>(rows);
  rowsRef.current = rows;
  const [caret, setCaret] = useState(0);
  const [moved, setMoved] = useState<Moved>(null);
  const movedRef = useRef<Moved>(null);
  // A completion replaces the first word through the browser's editing: its input event must not reopen the menu.
  const completing = useRef(false);
  const open = useOpenMenu() === "slash";

  const handle = useMemo(() => {
    const move = (m: Moved) => {
      movedRef.current = m;
      setMoved(m);
    };
    const pick = (name: string, sendNow: boolean) => {
      const { draftKey, composer, running } = live.current;
      drafts.set(draftKey, withCommand(drafts.text(draftKey), name));
      closeMenu("slash");
      composer.submit(sendNow && running() ? { sendNow: true } : undefined);
    };
    const complete = (name: string) => {
      const { draftKey, composer } = live.current;
      const text = drafts.text(draftKey);
      const end = firstWordEnd(text);
      completing.current = true;
      composer.replace(0, end, `/${name}${end === text.length ? " " : ""}`);
      completing.current = false;
      closeMenu("slash");
    };
    const onKey: MenuKey = (e) => {
      const ta = live.current.taRef.current;
      if (!ta) return false;
      const query = menuQuery(ta.value, ta.selectionStart);
      if (query === null) {
        closeMenu("slash");
        return false;
      }
      const ranked = rank(rowsRef.current, query);
      const active = activeRow(ranked, query, movedRef.current);
      const plain = !e.metaKey && !e.ctrlKey && !e.altKey && !e.shiftKey;
      if ((e.key === "ArrowDown" || e.key === "ArrowUp") && plain) {
        const next = stepRow(
          ranked.map((r) => r.row.name),
          active,
          e.key === "ArrowDown",
        );
        if (next) move({ query, name: next });
        return true;
      }
      if (e.key === "Enter" && !e.metaKey && !e.altKey && !e.shiftKey) {
        // With nothing highlighted the text goes as typed: the box's Enter, or the queue's ⌃Enter.
        if (active === null) {
          closeMenu("slash");
          return false;
        }
        pick(active, e.ctrlKey);
        return true;
      }
      if (e.key === "Tab" && plain) {
        const name = active ?? ranked[0]?.row.name;
        if (name) complete(name);
        return true;
      }
      return false;
    };
    const onEdit = (text: string, at: number) => {
      setCaret(at);
      if (completing.current) return;
      const query = menuQuery(text, at);
      const kind = openKind();
      if (query !== null && kind === null && !live.current.answering) openMenu("slash", { onKey });
      else if (query === null) closeMenu("slash");
    };
    return { move, pick, onEdit };
  }, []);

  // The caret leaving the first word, or the box losing focus, closes it.
  useEffect(() => {
    const ta = d.taRef.current;
    if (!open || !ta) return;
    const onSelect = () => {
      if (document.activeElement !== ta) return;
      setCaret(ta.selectionStart);
      if (menuQuery(ta.value, ta.selectionStart) === null) closeMenu("slash");
    };
    const onBlur = () => closeMenu("slash");
    document.addEventListener("selectionchange", onSelect);
    ta.addEventListener("blur", onBlur);
    return () => {
      document.removeEventListener("selectionchange", onSelect);
      ta.removeEventListener("blur", onBlur);
    };
  }, [open, d.taRef]);

  useEffect(() => {
    if (d.answering) closeMenu("slash");
  }, [d.answering]);

  useEscape(() => closeMenu("slash"), open);

  const query = open ? menuQuery(d.text, caret) : null;
  const menu =
    open && query !== null ? (
      <SlashMenu
        query={query}
        commands={d.commands}
        rows={rows}
        moved={moved}
        onMove={(name) => handle.move({ query, name })}
        onPick={(name) => handle.pick(name, false)}
      />
    ) : null;
  const listedRows = d.commands?.rows ?? [];
  return { onEdit: handle.onEdit, menu, ghost: ghost(d.text, d.text.length, listedRows) };
}

/** Four rows of the atom: the least the menu shrinks to. */
export const FOUR_ROWS = 4 * 28;

/** The room above the composer card, up to the top of the pane's content: a request card's top is covered first. */
export function roomAbove(el: HTMLElement): number {
  const bottom = el.getBoundingClientRect().bottom;
  let pane = el.parentElement;
  while (pane && !pane.querySelector(".chat-scroller")) pane = pane.parentElement;
  const top = pane?.querySelector(".chat-scroller")?.getBoundingClientRect().top ?? 0;
  return bottom - top - 8;
}

export function SlashMenu({
  query,
  commands,
  rows,
  moved,
  onMove,
  onPick,
}: {
  query: string;
  commands: CommandList | null;
  rows: CommandRow[];
  moved: Moved;
  onMove: (name: string) => void;
  onPick: (name: string) => void;
}) {
  const ref = useRef<HTMLDivElement | null>(null);
  const [room, setRoom] = useState<number | undefined>(undefined);
  useLayoutEffect(() => {
    const measure = () => ref.current && setRoom(Math.max(FOUR_ROWS, roomAbove(ref.current)));
    measure();
    window.addEventListener("resize", measure);
    return () => window.removeEventListener("resize", measure);
  }, []);

  const ranked = useMemo(() => rank(rows, query), [rows, query]);
  const active = activeRow(ranked, query, moved);
  const items = ranked.map(
    ({ row, alias }): MenuItem => ({
      key: row.name,
      selected: false,
      onSelect: () => {},
      title: `/${row.name}: Enter runs it, Tab completes it`,
      data: { "data-chat-command": row.name },
      node: (
        <span className="flex min-w-0 items-baseline gap-2">
          <span className="max-w-[12rem] shrink-0 truncate font-mono text-[var(--color-accent)]">
            /{row.name}
          </span>
          {alias && <span className="shrink-0 text-[var(--color-text-dim)]">({alias})</span>}
          <span className="min-w-0 flex-1 truncate text-[var(--color-text-dim)]">{row.description}</span>
          {row.source && <span className="shrink-0 text-[var(--color-text-dim)]">{row.source === "project" ? "project" : "claude.ai"}</span>}
        </span>
      ),
    }),
  );
  const foot = "px-3 py-1.5 text-[11px] text-[var(--color-text-dim)]";
  return (
    <div
      ref={ref}
      data-chat-menu="slash"
      // A press anywhere on the menu leaves focus in the box.
      onMouseDown={(e) => e.preventDefault()}
      className="overflow-hidden rounded-lg border border-[var(--color-border)] bg-[var(--color-surface)] shadow-lg"
    >
      {commands === null ? (
        <div className={foot}>Claude lists its commands once it has started in this folder. Send a message, then type / again.</div>
      ) : (
        <MenuList
          items={() => items}
          query={query}
          empty={`No command matches /${query}`}
          onClose={() => closeMenu("slash")}
          checks={false}
          active={active}
          onActive={onMove}
          onPick={(it) => onPick(it.key)}
          pickOnTab={false}
          keepFocus
          maxHeight={room === undefined ? undefined : Math.min(256, room)}
        />
      )}
      {commands && !commands.own && <div className={`border-t border-[var(--color-border)] ${foot}`}>This folder's own commands show once Claude has started here.</div>}
    </div>
  );
}
