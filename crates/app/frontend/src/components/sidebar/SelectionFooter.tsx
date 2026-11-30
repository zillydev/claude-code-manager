import Spinner from "../Spinner";
import { deleteLabels } from "../../lib/stopPrompt";
import type { SessionSelection } from "../../hooks/useSessionSelection";

/** The list's footer: the session count, or what's picked and what to do with it. */
export default function SelectionFooter({
  sel,
  shown,
  total,
}: {
  sel: SessionSelection;
  shown: number;
  total: number;
}) {
  const { picks, bulkDeleting, confirmBulk, setConfirmBulk, deletePicks } = sel;
  return picks.length > 0 ? (
    <div className="px-2 py-1 border-t border-[var(--color-border)] flex items-center gap-2 text-xs">
      <span className="text-[var(--color-text)]">{picks.length} selected</span>
      <button
        disabled={bulkDeleting}
        title={deleteLabels(picks).title}
        onClick={() => {
          if (!confirmBulk) setConfirmBulk(true);
          else void deletePicks();
        }}
        className={`ml-auto flex items-center gap-1 px-2 py-0.5 rounded border border-[var(--color-error)] text-[var(--color-error)] hover:bg-[var(--color-error)] hover:text-white disabled:opacity-50 ${
          confirmBulk ? "font-medium" : ""
        }`}
      >
        {bulkDeleting && <Spinner />}
        {confirmBulk ? deleteLabels(picks).armed : "Delete"}
      </button>
      <button
        onClick={sel.clear}
        title="Clear the selection (Esc)"
        className="px-2 py-0.5 rounded text-[var(--color-text-dim)] hover:text-[var(--color-text)]"
      >
        Clear
      </button>
    </div>
  ) : (
    <div className="p-1.5 border-t border-[var(--color-border)] text-[10px] text-[var(--color-text-dim)] text-center">
      {shown}/{total} sessions
    </div>
  );
}
