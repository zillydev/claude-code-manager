import type { HTMLAttributes, ReactNode } from "react";

/** What came of something in Claude's column: a dim `⎿` in a gutter in the reply's column, the outcome beside it.
 *  `tucked` pulls it up into the turn above, by half the transcript's turn gap. */
export function OutcomeRow({ children, tucked, className, ...rest }: { children: ReactNode; tucked?: boolean } & HTMLAttributes<HTMLDivElement>) {
  return (
    <div {...rest} className={`flex items-baseline pl-4 text-sm text-[var(--color-text-dim)] ${tucked ? "-mt-2" : ""} ${className ?? ""}`}>
      <span aria-hidden className="w-5 shrink-0 select-none">⎿</span>
      <div className="min-w-0 flex-1 wrap-anywhere">{children}</div>
    </div>
  );
}
