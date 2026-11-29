import Chip from "./atoms/Chip";
import { chipText, shown } from "../lib/model";
import { useOpenMenu } from "../lib/dockMenu";
import { modelStore, useModel } from "../lib/modelStore";

/** The model and effort that will answer the next message, as Claude reports them; a click opens the model menu. */
export default function ModelChip({ sessionId, cwd, onOpen }: { sessionId: string; cwd: string | null; onOpen?: () => void }) {
  const v = useModel(sessionId, cwd);
  const open = useOpenMenu() === "model";
  const s = v ? shown(v.applied, v.pick, v.defaults, v.models) : null;
  const narrow = chipText(s, true);
  const rest = chipText(s, false).slice(narrow.length);
  const toggle = () => {
    if (open) return modelStore.closeModelMenu();
    modelStore.openModelMenu(sessionId, "model");
    onOpen?.();
  };
  return (
    <span
      data-chat-model
      data-model={s?.model ?? ""}
      data-effort={s?.effort ?? undefined}
      data-pending={v?.pending || undefined}
      className={`min-w-0 shrink ${v?.pending ? "opacity-60" : ""}`}
    >
      <Chip onClick={toggle} title="Model and effort (⌥P)">
        {narrow}
        {rest && <span className="@max-[30rem]:hidden">{rest}</span>}
      </Chip>
    </span>
  );
}
