import type { HTMLAttributes, Ref } from "react";

/** The bordered surface for anything that asks or reports. */
export default function Card({
  className = "",
  ref,
  ...rest
}: HTMLAttributes<HTMLDivElement> & { ref?: Ref<HTMLDivElement> } & Record<`data-${string}`, unknown>) {
  return (
    <div
      ref={ref}
      {...rest}
      className={`rounded-lg border border-[var(--color-border)] bg-[var(--color-surface)] px-3 py-2.5 ${className}`}
    />
  );
}
