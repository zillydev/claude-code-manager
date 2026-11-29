import type { ReactNode } from "react";
import Button from "./Button";

const TONE = {
  info: "text-[var(--color-text-dim)]",
  warning: "text-[var(--color-system)]",
  error: "text-[var(--color-error)]",
} as const;

export interface NoticeAction {
  label: string;
  onClick: () => void;
  primary?: boolean;
  title?: string;
  data?: Record<`data-${string}`, string>;
}

/** What happened and what to do next, said where it happened, with its buttons. */
export default function Notice({
  tone = "info",
  children,
  actions = [],
  title,
  ...data
}: {
  tone?: keyof typeof TONE;
  children: ReactNode;
  /** The tooltip: the raw words behind a sentence, when there are any. */
  title?: string;
  actions?: NoticeAction[];
} & Record<`data-${string}`, unknown>) {
  return (
    <div {...data} title={title} className={`flex flex-wrap items-center gap-2 px-1 text-xs ${TONE[tone]}`}>
      <span className="min-w-0 flex-1 whitespace-pre-wrap wrap-anywhere">{children}</span>
      {actions.map((a) => (
        <Button key={a.label} kind={a.primary ? "primary" : "secondary"} onClick={a.onClick} title={a.title} {...a.data}>
          {a.label}
        </Button>
      ))}
    </div>
  );
}

/** The raw words under a notice's sentence (stderr's line, Claude's text, a backend error): one dim line, selectable,
 *  the whole text in its tooltip. */
export function NoticeDetail({ text, title, ...data }: { text: string; title?: string | null } & Record<`data-${string}`, unknown>) {
  return (
    <span {...data} title={title ?? text} className="block select-text text-xs text-[var(--color-text-dim)] wrap-anywhere">
      {text}
    </span>
  );
}
