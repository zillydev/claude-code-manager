import { useLayoutEffect, useRef, useState, type KeyboardEvent } from "react";
import { CornerDownLeft, Pencil, X } from "lucide-react";
import Button from "./atoms/Button";
import { isBehind, type PendingPrompt } from "../lib/chat";
import { imeKey } from "../lib/chatKeys";
import { useDock } from "../hooks/useDock";
import { useQueue } from "../hooks/useQueue";

/** `model`'s ⌥ keys, matched by `code`: a focused row leaves them to the pane. */
const PANE_ALT_CODES = new Set(["KeyP", "KeyT", "KeyO"]);

export type RowKey = "prev" | "next" | "edit" | "withdraw" | "toggle" | "send-now" | "swallow" | "box" | null;

type RowKeyEvent = Pick<KeyboardEvent, "key" | "code" | "metaKey" | "ctrlKey" | "altKey" | "shiftKey" | "keyCode"> & { isComposing: boolean };

/** What a keydown on a focused queued row does; null leaves it to the page (Tab, Esc, ⌃C, ⌥P). Pure. */
export function rowKey(e: RowKeyEvent, ctx: { request: boolean }): RowKey {
  if (imeKey(e)) return null;
  const plain = !e.metaKey && !e.ctrlKey && !e.altKey && !e.shiftKey;
  if (plain) {
    if (e.key === "ArrowUp") return "prev";
    if (e.key === "ArrowDown") return "next";
    if (e.key === "Enter") return "edit";
    if (e.key === "Backspace" || e.key === "Delete") return "withdraw";
    if (e.key === " ") return "toggle";
  }
  // Send now would stop the turn a waiting request is part of.
  if (e.key === "Enter" && e.ctrlKey && !e.metaKey && !e.altKey && !e.shiftKey) return ctx.request ? "swallow" : "send-now";
  if (e.key.length !== 1 || e.key === " " || e.metaKey || e.ctrlKey) return null;
  if (e.altKey && PANE_ALT_CODES.has(e.code)) return null;
  return "box";
}

/** The prompts waiting behind the running turn, oldest first, in the dock's `queue` slot: each readable in full,
 *  editable and withdrawable until Claude takes it. */
export default function QueueTray({ onFloor }: { onFloor?: (px: number) => void }) {
  const { sessionId, chat, composer } = useDock();
  const { tracker, takeBack, sendNow } = useQueue(sessionId);
  const [open, setOpen] = useState<ReadonlySet<string>>(new Set());
  const rootRef = useRef<HTMLDivElement>(null);
  const rows = chat.state.prompts.filter(isBehind);
  const request = chat.state.requests.length > 0;

  // The least the slot keeps when a card above it takes the dock: one closed row.
  useLayoutEffect(() => {
    const root = rootRef.current;
    if (!onFloor) return;
    if (!root) return onFloor(0);
    const measure = () => {
      const first = root.querySelector<HTMLElement>("[data-chat-queued]:not([data-open])");
      if (first) onFloor(Math.ceil(first.offsetHeight));
    };
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(root);
    return () => ro.disconnect();
  }, [onFloor, rows.length]);

  if (!rows.length) return null;

  const rowEls = () => [...(rootRef.current?.querySelectorAll<HTMLElement>("[data-chat-queued]") ?? [])];
  const taking = (p: PendingPrompt) => tracker.taking.includes(p.uuid);
  const takeable = (p: PendingPrompt) => p.state === "queued" && !taking(p);
  const toggle = (uuid: string) =>
    setOpen((s) => {
      const next = new Set(s);
      if (!next.delete(uuid)) next.add(uuid);
      return next;
    });
  const edit = (p: PendingPrompt) => {
    if (takeable(p)) takeBack([p], { toBox: true });
    composer.focus();
  };
  const withdraw = (p: PendingPrompt, i: number, fromKey: boolean) => {
    if (!takeable(p)) return;
    takeBack([p], { toBox: false });
    if (!fromKey) return;
    const next = rowEls()[i + 1];
    if (next) next.focus();
    else composer.focus();
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>, p: PendingPrompt, i: number) => {
    if (e.target !== e.currentTarget) return;
    const act = rowKey({ ...e, isComposing: e.nativeEvent.isComposing }, { request });
    if (act === null) return;
    if (act === "box") return composer.focus();
    e.preventDefault();
    if (act === "prev") rowEls()[i - 1]?.focus();
    else if (act === "next") rowEls()[i + 1]?.focus();
    else if (act === "edit") edit(p);
    else if (act === "withdraw") withdraw(p, i, true);
    else if (act === "toggle") toggle(p.uuid);
    else if (act === "send-now") sendNow();
  };

  return (
    <div ref={rootRef} data-chat-queue className="flex flex-col gap-1">
      {rows.map((p, i) => {
        const sending = p.state === "sending";
        const busy = taking(p);
        const opened = open.has(p.uuid);
        return (
          <div
            key={p.uuid}
            data-chat-queued={p.uuid}
            data-taking={busy || undefined}
            data-sending={sending || undefined}
            data-open={opened || undefined}
            tabIndex={0}
            aria-label={`Queued message: ${p.text.slice(0, 80)}`}
            onKeyDown={(e) => onKeyDown(e, p, i)}
            className={`flex items-start gap-2 rounded-lg border border-dashed border-[var(--color-border)] bg-[var(--color-surface)] px-3 py-1.5 outline-none focus-visible:border-[var(--color-text-dim)] ${busy ? "opacity-50" : ""}`}
          >
            <div className="min-w-0 flex-1">
              <div className="text-xs text-[var(--color-text-dim)]">{sending ? "Sending…" : "Queued"}</div>
              <div
                onClick={() => toggle(p.uuid)}
                className={`cursor-pointer text-sm whitespace-pre-wrap wrap-anywhere text-[var(--color-text)] ${opened ? "" : "line-clamp-2"}`}
              >
                {p.text}
              </div>
            </div>
            {!sending && (
              <div className="flex shrink-0 items-center gap-0.5 pt-0.5">
                {i === 0 && !request && (
                  <Button kind="ghost" tabIndex={-1} disabled={busy} title="Send now (⌃Enter)" data-chat-queue-send-now onClick={sendNow}>
                    <CornerDownLeft size={13} />
                  </Button>
                )}
                <Button kind="ghost" tabIndex={-1} disabled={busy} title="Edit in the box (Enter)" data-chat-queue-edit onClick={() => edit(p)}>
                  <Pencil size={13} />
                </Button>
                <Button kind="ghost" tabIndex={-1} disabled={busy} title="Withdraw (Backspace)" data-chat-queue-withdraw onClick={() => withdraw(p, i, false)}>
                  <X size={13} />
                </Button>
              </div>
            )}
          </div>
        );
      })}
    </div>
  );
}
