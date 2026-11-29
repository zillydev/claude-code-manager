import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import Card from "./atoms/Card";
import { PANE_KEYS } from "../lib/chatKeys";
import { useEscape } from "../lib/escStack";

/** ⌘/: every key of the chat pane, from `PANE_KEYS` beside the pane's handler. It is open while it holds the keyboard, so
 *  the box, the dock's menus and a card behind it take no key; closing gives focus back to where it was. */
export default function KeysList({ onClose }: { onClose: () => void }) {
  const ref = useRef<HTMLDivElement | null>(null);
  // Read while rendering, before the list takes focus: an effect re-run would read the list itself.
  const [before] = useState(() => document.activeElement);
  useEffect(() => {
    ref.current?.focus({ preventScroll: true });
  }, []);
  // Esc, ⌘/ and a click outside give the keyboard back; a shortcut that took it elsewhere keeps it there.
  const close = () => {
    if (before instanceof HTMLElement && before.isConnected) before.focus({ preventScroll: true });
    onClose();
  };
  useEscape(close);

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    // ⌘. stops Claude from anywhere in the window, over the list too.
    if (e.metaKey && e.key === ".") return;
    e.stopPropagation();
    if (e.key === "Tab") e.preventDefault();
    if (e.metaKey && !e.ctrlKey && e.key === "/") {
      e.preventDefault();
      close();
    }
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/30" onMouseDown={close}>
      <Card
        data-keys-list
        role="dialog"
        aria-modal="true"
        aria-label="Keys"
        className="flex max-h-[calc(100%-2rem)] w-[min(32rem,calc(100%-2rem))] flex-col shadow-lg"
        onMouseDown={(e) => {
          e.stopPropagation();
          // A press outside the rows would leave the keyboard on the body, where the pane takes it.
          if (!ref.current?.contains(e.target as Node)) e.preventDefault();
        }}
        onKeyDown={onKeyDown}
        onBlur={(e) => {
          // A shortcut that moves the keyboard elsewhere (⌘3, ⌘⇧F) closes the list; leaving the app does not.
          if (e.relatedTarget instanceof Node && !e.currentTarget.contains(e.relatedTarget)) onClose();
        }}
      >
        <div className="mb-2 shrink-0 text-sm text-[var(--color-text)]">Keys in a chat session</div>
        {/* Focused, a window too short for every row scrolls them with ↑ / ↓, PageUp / PageDown and Space. */}
        <div ref={ref} tabIndex={-1} data-keys-rows className="min-h-0 overflow-y-auto outline-none [scrollbar-gutter:stable]">
          <table className="w-full text-xs">
            <tbody>
              {PANE_KEYS.map((k) => (
                <tr key={k.keys}>
                  <td className="whitespace-nowrap py-1 pr-4 align-top font-mono text-[var(--color-text)]">{k.keys}</td>
                  <td className="py-1 text-[var(--color-text-dim)]">{k.does}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </Card>
    </div>
  );
}
