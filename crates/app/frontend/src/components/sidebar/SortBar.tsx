import type { SortField, SortDir } from "../../types";

/** The column headers over the session list; clicking the active one flips its direction. */
export default function SortBar({
  sortField,
  sortDir,
  toggleSort,
}: {
  sortField: SortField;
  sortDir: SortDir;
  toggleSort: (field: SortField) => void;
}) {
  const arrow = (field: SortField) =>
    sortField === field ? (sortDir === "desc" ? " ↓" : " ↑") : "";

  return (
    <div className="flex text-[10px] border-b border-[var(--color-border)] bg-[var(--color-bg)]">
      {(
        [
          ["project", "Project"],
          ["title", "Title"],
          ["updated", "Updated"],
          ["tokens", "Tokens"],
        ] as [SortField, string][]
      ).map(([field, label]) => (
        <button
          key={field}
          onClick={() => toggleSort(field)}
          className={`flex-1 px-1.5 py-1 text-left hover:text-[var(--color-text)] transition-colors ${
            sortField === field
              ? "text-[var(--color-accent)]"
              : "text-[var(--color-text-dim)]"
          }`}
        >
          {label}
          {arrow(field)}
        </button>
      ))}
    </div>
  );
}
