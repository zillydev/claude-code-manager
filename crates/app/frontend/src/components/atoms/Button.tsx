import type { ButtonHTMLAttributes, ReactNode, Ref } from "react";

/** primary: the one thing to do; secondary: an alternative; ghost: a quiet control in a toolbar. */
export type ButtonKind = "primary" | "secondary" | "ghost";

const KIND: Record<ButtonKind, string> = {
  primary: "bg-[var(--color-accent-emphasis)] text-white hover:brightness-110",
  secondary:
    "border border-[var(--color-border)] text-[var(--color-text-dim)] hover:text-[var(--color-text)] hover:border-[var(--color-accent)]",
  ghost: "text-[var(--color-text-dim)] hover:text-[var(--color-text)] hover:bg-[var(--color-surface-hover)]",
};

export default function Button({
  kind = "secondary",
  round = false,
  keyHint,
  children,
  className = "",
  title,
  ...rest
}: ButtonHTMLAttributes<HTMLButtonElement> & {
  ref?: Ref<HTMLButtonElement>;
  kind?: ButtonKind;
  /** A 28 px circle holding an icon (the send button). */
  round?: boolean;
  /** The action's key, drawn dim after the label and added to the tooltip. */
  keyHint?: string;
  children: ReactNode;
}) {
  const shape = round ? "h-7 w-7 justify-center rounded-full" : "h-6 gap-1 rounded px-2";
  return (
    <button
      type="button"
      title={title && keyHint ? `${title} (${keyHint})` : title}
      className={`inline-flex shrink-0 items-center text-xs transition-colors cursor-pointer disabled:cursor-default disabled:opacity-40 ${shape} ${KIND[kind]} ${className}`}
      {...rest}
    >
      {children}
      {keyHint && !round && <span className="opacity-60">{keyHint}</span>}
    </button>
  );
}
