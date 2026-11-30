import type { ReactNode } from "react";
import { Check, Circle, PenLine, Square, type LucideIcon } from "lucide-react";
import type { AskReply } from "../lib/askQuestion";
import { makeSegId } from "../lib/segments";

/** An answered AskUserQuestion on the user's side, since the answer is the user's input. Each row ends in a `\n`
 *  that draws nothing, so find never matches across two rows run together in textContent. */
export function AskAnswer({ reply, turnIndex, blockIndex }: { reply: AskReply; turnIndex: number; blockIndex: number }) {
  return (
    <div className="flex justify-end my-3">
      <div
        data-seg-id={makeSegId(turnIndex, blockIndex, "ask-answer")}
        className="max-w-[75%] min-w-0 rounded-lg border border-[var(--color-border)] bg-[var(--color-surface)] px-3 py-2.5 text-sm divide-y divide-[var(--color-border)]"
      >
        {reply.items.map((it, i) => (
          <div key={i} className="py-2 first:pt-0 last:pb-0">
            {it.header && (
              <span className="block mb-0.5 text-[11px] uppercase tracking-wider text-[var(--color-text-dim)]">
                {it.header}
                {it.multiSelect ? " · pick any" : ""}
                {"\n"}
              </span>
            )}
            <span className="block mb-1.5 font-medium text-[var(--color-text)] wrap-anywhere">
              {it.question}
              {"\n"}
            </span>
            <div data-answer-options className="flex flex-col gap-1">
              {it.options.map((o, j) => (
                <div key={j}>
                  <AnswerRow
                    picked={o.picked}
                    icon={o.picked ? Check : it.multiSelect ? Square : Circle}
                    kind="option"
                  >
                    <span className={o.picked ? "font-medium" : undefined}>{o.label}</span>
                    {o.description && <span className="opacity-75"> — {o.description}</span>}
                  </AnswerRow>
                  {o.preview && (
                    <pre className="ml-8 mt-1 border-l-2 border-[var(--color-border)] pl-2 text-xs text-[var(--color-text-dim)] whitespace-pre-wrap wrap-anywhere">
                      {o.preview}
                      {"\n"}
                    </pre>
                  )}
                </div>
              ))}
              {it.typed && (
                <AnswerRow picked icon={PenLine} kind="typed">
                  <span className="text-[var(--color-text)] whitespace-pre-wrap">{it.typed}</span>
                </AnswerRow>
              )}
            </div>
          </div>
        ))}
        {reply.outcome && (
          <span className="block pt-2 italic text-[var(--color-text-dim)]">
            {reply.outcome.text.replace(/^\s*↳ /, "")}
          </span>
        )}
      </div>
    </div>
  );
}

/** One row of an answer bubble: a fixed-size icon centred on the first line, so a wrapped description keeps it
 *  in place. Picked rows are filled; the column's gap keeps two of them from merging into one block. */
function AnswerRow({
  picked,
  icon: Icon,
  kind,
  children,
}: {
  picked: boolean;
  icon: LucideIcon;
  kind: "option" | "typed";
  children: ReactNode;
}) {
  return (
    <div
      data-answer-row={kind}
      data-picked={picked || undefined}
      className={`flex items-start gap-2 rounded-md px-2 py-1 ${
        picked
          ? "text-[var(--color-accent)] bg-[color-mix(in_srgb,var(--color-accent)_14%,transparent)]"
          : "text-[var(--color-text-dim)]"
      }`}
    >
      <span aria-hidden className="flex h-[1lh] w-4 shrink-0 items-center justify-center">
        <Icon size={14} strokeWidth={picked ? 2.75 : 2} />
      </span>
      <span className="min-w-0 wrap-anywhere">{children}</span>
      {"\n"}
    </div>
  );
}
