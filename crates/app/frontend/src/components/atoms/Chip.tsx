import type { ReactNode } from "react";
import { X } from "lucide-react";

/** A small pill: a value to read, or to click when `onClick` is given; ✕ when it can be removed. */
export default function Chip({
  children,
  icon,
  onClick,
  onRemove,
  title,
}: {
  children: ReactNode;
  icon?: ReactNode;
  onClick?: () => void;
  onRemove?: () => void;
  title?: string;
}) {
  const body = (
    <>
      {icon}
      <span className="truncate">{children}</span>
    </>
  );
  return (
    <span className="inline-flex min-w-0 items-center rounded text-xs text-[var(--color-text-dim)]">
      {onClick ? (
        <button
          type="button"
          onClick={onClick}
          title={title}
          className="inline-flex min-w-0 items-center gap-1 rounded px-1.5 py-0.5 hover:bg-[var(--color-surface-hover)] hover:text-[var(--color-text)] cursor-pointer"
        >
          {body}
        </button>
      ) : (
        <span title={title} className="inline-flex min-w-0 items-center gap-1 px-1.5 py-0.5">
          {body}
        </span>
      )}
      {onRemove && (
        <button type="button" onClick={onRemove} title="Remove" className="rounded p-0.5 hover:text-[var(--color-text)] cursor-pointer">
          <X size={11} />
        </button>
      )}
    </span>
  );
}
