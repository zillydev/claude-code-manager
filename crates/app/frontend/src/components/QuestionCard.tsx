import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent, type MouseEvent, type ReactNode } from "react";
import { Check, ChevronLeft, ChevronRight, Circle, PenLine, Square } from "lucide-react";
import type { ChatRequest } from "../lib/chat";
import { imeKey, isControl } from "../lib/chatKeys";
import { ARRIVAL_DWELL_MS, keysLine, type CardInput, type CardState } from "../lib/requestCard";
import { SCROLL_PX, type Height } from "../lib/appearance";
import BodyBox from "./BodyBox";
import { PlainMarkdown } from "./markdown";
import Card from "./atoms/Card";
import Button from "./atoms/Button";

type QuestionRequest = Extract<ChatRequest, { kind: "question" }>;

export interface RequestCardProps<R extends ChatRequest> {
  request: R;
  state: CardState;
  boxText: string;
  /** Steps the card; true when the input was used. */
  onStep: (input: CardInput) => boolean;
  /** The least height the card can shrink to: its head, one row and its keys line. */
  onFloor?: (px: number) => void;
}

const CARD_KEYS = new Set(["ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight", "Enter", " "]);
/** `model`'s ⌥ keys, matched by `code`: a focused card leaves them to the pane. */
const PANE_ALT_CODES = new Set(["KeyP", "KeyT", "KeyO"]);

const PREVIEW_HEIGHT: Height = { kind: "scroll" };
const ACTIVE_ROW = "bg-[var(--color-surface-hover)] ring-1 ring-inset ring-[var(--color-accent)]";

const box = () => document.querySelector<HTMLTextAreaElement>("[data-chat-dock] textarea[data-chat-input]");

/** What a keydown on a focused card does: `step` the card (its keys, a bare number), `box` (focus the box, the key
 *  landing there, ⌥ and a number's symbol included), or `pane` (left to the pane's handler: the stops, ⌥P / ⌥T / ⌥O,
 *  and a control's own Enter and Space when `onControl`). */
export function focusedCardKey(
  e: {
    key: string;
    code?: string;
    metaKey: boolean;
    ctrlKey: boolean;
    altKey: boolean;
    shiftKey: boolean;
  },
  onControl = false,
): "step" | "box" | "tab" | "pane" {
  const plain = !e.metaKey && !e.ctrlKey && !e.altKey && !e.shiftKey;
  if (e.key === "Tab") return "tab";
  // A key meant for a control inside the card (a chevron, a body's toggle) must not answer.
  if (onControl && (e.key === "Enter" || e.key === " ")) return "pane";
  if (plain && (CARD_KEYS.has(e.key) || /^[1-9]$/.test(e.key))) return "step";
  if (e.altKey && !e.metaKey && !e.ctrlKey && e.code && PANE_ALT_CODES.has(e.code)) return "pane";
  return e.key.length === 1 && !e.metaKey && !e.ctrlKey ? "box" : "pane";
}

/** The frame both cards share: the head and the keys line stay, the middle scrolls; focused only by Shift+Tab. */
export function RequestFrame({
  state,
  activeKey,
  onStep,
  onFloor,
  head,
  keys,
  children,
  ...data
}: {
  state: CardState;
  /** Names the highlighted row, which is kept in view. */
  activeKey: string;
  onStep: (input: CardInput) => boolean;
  onFloor?: (px: number) => void;
  head: ReactNode;
  keys: (focused: boolean) => string;
  children: ReactNode;
} & Record<`data-${string}`, unknown>) {
  const rootRef = useRef<HTMLDivElement>(null);
  const [focused, setFocused] = useState(false);

  // A card that goes while it has the keys hands them back to the box. A layout cleanup runs while the card is still in
  // the document, so it sees where focus is; with focus elsewhere (the body under an overlay included) it stays there.
  useLayoutEffect(() => {
    const root = rootRef.current;
    return () => {
      if (root?.contains(document.activeElement)) box()?.focus({ preventScroll: true });
    };
  }, []);

  // The head and the keys line stay in view and the rows scroll between them, at least one row showing: the slot's
  // floor, which CSS cannot read from the rows' own heights.
  useLayoutEffect(() => {
    const root = rootRef.current;
    if (!root || !onFloor) return;
    const measure = () => {
      const [head, middle, keys] = [...root.children] as HTMLElement[];
      const row = middle.querySelector<HTMLElement>("[data-chat-option]");
      const one = Math.min(row ? row.offsetTop - middle.offsetTop + row.offsetHeight : 32, middle.scrollHeight);
      const chrome = root.offsetHeight - root.clientHeight + parseFloat(getComputedStyle(root).paddingTop) * 2;
      onFloor(Math.ceil(head.offsetHeight + one + keys.offsetHeight + parseFloat(getComputedStyle(keys).marginTop) + chrome));
    };
    measure();
    const ro = new ResizeObserver(measure);
    for (const el of root.children) ro.observe(el);
    return () => ro.disconnect();
  }, [onFloor]);

  // The row Enter takes stays in view as the keys move it, and as the dock resizes the options' scroller.
  const active = activeKey;
  useEffect(() => {
    const options = rootRef.current?.children[1];
    if (!options) return;
    const reveal = () => options.querySelector("[data-active]")?.scrollIntoView({ block: "nearest" });
    reveal();
    const ro = new ResizeObserver(reveal);
    ro.observe(options);
    return () => ro.disconnect();
  }, [active]);

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (imeKey({ isComposing: e.nativeEvent.isComposing, keyCode: e.keyCode })) return;
    const what = focusedCardKey(e, e.target !== e.currentTarget && isControl(e.target));
    if (what === "pane") return;
    if (what === "tab") {
      e.preventDefault();
      e.stopPropagation();
      box()?.focus();
      return;
    }
    if (what === "step") {
      const input: CardInput = /^[1-9]$/.test(e.key)
        ? { kind: "digit", n: Number(e.key), at: e.timeStamp }
        : { kind: "key", key: e.key as "Enter", at: e.timeStamp };
      if (onStep(input)) {
        e.preventDefault();
        e.stopPropagation();
      }
      return;
    }
    // Focus moves before the browser acts on the key, so the character lands in the box.
    e.stopPropagation();
    box()?.focus();
  };

  return (
    <Card
      ref={rootRef}
      tabIndex={-1}
      {...data}
      data-ready-at={state.shownAt + ARRIVAL_DWELL_MS}
      data-sending={state.sending ? "" : undefined}
      onFocus={() => setFocused(true)}
      onBlur={(e) => {
        if (!rootRef.current?.contains(e.relatedTarget as Node | null)) setFocused(false);
      }}
      onKeyDown={onKeyDown}
      // A click chooses without taking the keyboard from the box: only Shift+Tab focuses the card.
      onMouseDown={(e: MouseEvent) => e.preventDefault()}
      className="grid min-h-0 flex-1 grid-rows-[auto_minmax(0,1fr)_auto] text-sm outline-none focus-within:border-[var(--color-accent)]"
    >
      <div className="min-w-0">{head}</div>
      <div className={`min-h-0 overflow-y-auto ${state.sending ? "opacity-50" : ""}`}>{children}</div>
      <div data-chat-request-keys className="mt-2 text-xs text-[var(--color-text-dim)] wrap-anywhere">
        {keys(focused)}
      </div>
    </Card>
  );
}

/** One choosable row: a click on it steps the card as the key would. */
export function OptionRow({
  active,
  picked,
  title,
  onPick,
  children,
  ...data
}: {
  active: boolean;
  picked?: boolean;
  title: string;
  onPick: (at: number) => void;
  children: ReactNode;
} & Record<`data-${string}`, unknown>) {
  return (
    <button
      type="button"
      tabIndex={-1}
      title={title}
      {...data}
      data-active={active ? "" : undefined}
      data-picked={picked ? "" : undefined}
      onClick={(e) => onPick(e.timeStamp)}
      className={`flex w-full cursor-pointer items-baseline gap-2 rounded px-2 py-1 text-left transition-colors ${
        active ? ACTIVE_ROW : "hover:bg-[var(--color-surface-hover)]"
      }`}
    >
      {children}
    </button>
  );
}

/** A waiting question: the box under it drives it (lib/requestCard.ts). */
export default function QuestionCard({ request, state, boxText, onStep, onFloor }: RequestCardProps<QuestionRequest>) {
  const { questions } = request;
  const question = questions[state.part];
  if (!question) return null;
  const n = question.options.length;
  const ticks = state.picked[state.part] ?? [];
  const hi = state.hi;
  const kept = state.typed[state.part];
  const preview = hi < n ? question.options[hi].preview : undefined;
  const several = questions.length > 1;
  const move = (key: "ArrowLeft" | "ArrowRight") => (e: MouseEvent) => onStep({ kind: "key", key, at: e.timeStamp });

  const head = (
    <>
      <div className="mb-1 flex items-center gap-2">
        {question.header && (
          <span className="rounded border border-[var(--color-border)] px-1.5 py-px text-xs text-[var(--color-text-dim)]">{question.header}</span>
        )}
        {several && (
          <span className="ml-auto flex items-center gap-0.5 text-xs text-[var(--color-text-dim)] tabular-nums">
            <Button kind="ghost" tabIndex={-1} title="Previous question (←)" disabled={state.part === 0} onClick={move("ArrowLeft")} className="!h-5 !px-0.5">
              <ChevronLeft size={12} />
            </Button>
            {state.part + 1} of {questions.length}
            <Button
              kind="ghost"
              tabIndex={-1}
              title="Next question (→)"
              disabled={state.part === questions.length - 1}
              onClick={move("ArrowRight")}
              className="!h-5 !px-0.5"
            >
              <ChevronRight size={12} />
            </Button>
          </span>
        )}
      </div>
      <div className="mb-2 text-sm font-medium text-[var(--color-text)] wrap-anywhere">{question.question}</div>
    </>
  );

  return (
    <RequestFrame
      state={state}
      activeKey={`${state.part}:${hi}`}
      onStep={onStep}
      onFloor={onFloor}
      head={head}
      keys={(focused) => keysLine(request, state, boxText, focused)}
      data-chat-question
      data-chat-part={state.part}
      data-chat-multi={question.multiSelect ? "" : undefined}
    >
      <div className="flex flex-col gap-1">
        {question.options.map((o, i) => {
          const picked = ticks.includes(i);
          const Icon = picked ? Check : question.multiSelect ? Square : Circle;
          return (
            <OptionRow
              key={i}
              active={hi === i}
              picked={picked}
              title={question.multiSelect ? "Tick (Space)" : "Choose (Enter)"}
              onPick={(at) => onStep({ kind: "click", row: i, at })}
              data-chat-option
              aria-pressed={question.multiSelect ? picked : undefined}
            >
              <span className="w-4 shrink-0 text-right text-xs text-[var(--color-text-dim)] tabular-nums">{i + 1}</span>
              <Icon size={12} className={`shrink-0 translate-y-px ${picked ? "text-[var(--color-accent)]" : "text-[var(--color-text-dim)]"}`} />
              <span className="min-w-0 wrap-anywhere">
                <span className={picked ? "font-medium text-[var(--color-text)]" : "text-[var(--color-text)]"}>{o.label}</span>
                {o.description && <span className="block text-xs text-[var(--color-text-dim)]">{o.description}</span>}
              </span>
            </OptionRow>
          );
        })}
        {kept !== undefined ? (
          <OptionRow active={hi === n} title="Choose (Enter)" onPick={(at) => onStep({ kind: "click", row: n, at })} data-chat-own-answer>
            <span className="w-4 shrink-0" />
            <PenLine size={12} className="shrink-0 translate-y-px text-[var(--color-text-dim)]" />
            <span className="min-w-0 wrap-anywhere text-[var(--color-text-dim)]">
              Your answer: <span className="text-[var(--color-text)]">{kept}</span>
            </span>
          </OptionRow>
        ) : (
          <div
            data-chat-own-answer
            data-active={hi === n ? "" : undefined}
            className={`flex items-baseline gap-2 rounded px-2 py-1 text-[var(--color-text-dim)] ${hi === n ? ACTIVE_ROW : ""}`}
          >
            <span className="w-4 shrink-0" />
            <PenLine size={12} className="shrink-0 translate-y-px" />
            <span className="min-w-0 wrap-anywhere">Or type your own answer in the box below</span>
          </div>
        )}
      </div>
      {preview && (
        <BodyBox height={PREVIEW_HEIGHT} scrollPx={SCROLL_PX.toolInput} lines={0} modeSeq={0}>
          {(style, ref) => (
            <div
              ref={ref}
              style={style}
              data-chat-preview
              className="mt-2 rounded border-l-2 border-l-[var(--color-border)] bg-[var(--color-tool-result-bg)] px-3 py-2 text-xs"
            >
              <PlainMarkdown text={preview} />
            </div>
          )}
        </BodyBox>
      )}
    </RequestFrame>
  );
}
