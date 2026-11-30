import type { SessionSummary } from "../../types";
import ContextMenu, { type MenuState } from "../ContextMenu";
import { menuItemClass } from "../Dropdown";
import { deleteLabels } from "../../lib/stopPrompt";
import type { SessionSelection } from "../../hooks/useSessionSelection";
import type { RowActions } from "./SessionRow";

/** Right-click menu for a row — the ⋯ menu's actions, or the picked rows' when it is one of several. */
export default function SessionContextMenu({
  menu,
  onClose,
  sel,
  actions,
  confirmDelete,
  setConfirmDelete,
  onDelete,
}: {
  menu: MenuState<SessionSummary>;
  onClose: () => void;
  sel: SessionSelection;
  actions: RowActions;
  confirmDelete: boolean;
  setConfirmDelete: (v: boolean) => void;
  onDelete: (sessions: SessionSummary[]) => void | Promise<void>;
}) {
  const { picks, selection } = sel;
  const s = menu.target;
  // Right-clicking one of several picked rows acts on all of them; any other row, on itself.
  const many = picks.length > 1 && selection.ids.has(s.id);
  const labels = deleteLabels(many ? picks : [s]);
  const item = (label: string, onClick: () => void) => (
    <button
      role="menuitem"
      className={menuItemClass}
      onClick={() => {
        onClose();
        onClick();
      }}
    >
      {label}
    </button>
  );
  return (
    <ContextMenu x={menu.x} y={menu.y} onClose={onClose}>
      {many ? (
        item("Clear selection", sel.clear)
      ) : (
        <>
          {item("Rename", () => actions.rename(s))}
          {item("Tags…", () => actions.editTags(s))}
          {item("Note…", () => actions.editNote(s))}
          {item("Copy link", () => actions.copyLink(s.id))}
        </>
      )}
      {/* Two clicks, like the ⋯ menu: a context menu is easy to hit
          by accident, and this deletes a session. */}
      <button
        role="menuitem"
        title={labels.title}
        className={`${menuItemClass} text-[var(--color-error)] ${confirmDelete ? "font-medium" : ""}`}
        onClick={() => {
          if (!confirmDelete) {
            setConfirmDelete(true);
            return;
          }
          onClose();
          setConfirmDelete(false);
          if (many) void sel.deletePicks();
          else void onDelete([s]);
        }}
      >
        {confirmDelete ? labels.armed : labels.idle}
      </button>
    </ContextMenu>
  );
}
