import type { SessionSummary } from "../types";
import type { Origin } from "../lib/sessionMarks";
import { useSessionMeta } from "../hooks/useSessionMeta";
import { forkLabel, sessionTitle } from "../lib/sessionMeta";

/** Under a fork's last copied message: everything above came from the parent. */
export default function ForkOrigin({
  origin,
  onOpen,
}: {
  origin: Origin;
  onOpen: (parent: SessionSummary, messageId?: string) => void;
}) {
  const { meta } = useSessionMeta();
  const { parent } = origin;
  const label = parent
    ? parent.forked_from
      ? forkLabel(meta, parent)
      : sessionTitle(meta, parent.id, parent.title)
    : null;
  return (
    <div className="flex items-center gap-3 my-3">
      <div className="flex-1 border-t border-[var(--color-border)]" />
      <div className="flex flex-wrap items-center justify-center gap-2">
        <span className="text-[10px] uppercase tracking-wider text-[var(--color-text-dim)] whitespace-nowrap">
          ⮌ forked from here · above is copied from
        </span>
        {parent && label ? (
          <button
            onClick={() => onOpen(parent, origin.parentMessage ?? undefined)}
            title={`Open ${label} at the fork point`}
            className="max-w-[16rem] truncate text-[10px] px-1.5 py-0.5 rounded border border-[var(--color-border)] text-[var(--color-text-dim)] hover:border-[var(--color-accent)] hover:text-[var(--color-accent)] transition-colors"
          >
            {label}
          </button>
        ) : (
          <span className="font-mono text-[10px] text-[var(--color-text-dim)]">{origin.parentId.slice(0, 8)}</span>
        )}
      </div>
      <div className="flex-1 border-t border-[var(--color-border)]" />
    </div>
  );
}
