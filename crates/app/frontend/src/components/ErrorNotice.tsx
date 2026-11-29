import { useEffect, useReducer } from "react";
import Notice, { NoticeDetail, type NoticeAction } from "./atoms/Notice";
import { isRunning } from "./Composer";
import { useDock } from "../hooks/useDock";
import { errorNotice, type NoticeAction as Action } from "../lib/chatErrors";
import { after } from "../lib/time";

/** setTimeout's longest delay; a weekly limit's reset is well inside it. */
const MAX_DELAY_MS = 2 ** 31 - 1;

/** The failure this window's host reported, in the dock's `notice` slot: what happened, what to do, and the button
 *  that does it. */
export default function ErrorNotice() {
  const { chat, composer } = useDock();
  const [, rerender] = useReducer((n: number) => n + 1, 0);
  const notice = errorNotice({ failure: chat.state.failure, running: isRunning(chat), now: new Date() });
  const resetsAt = notice?.resetsAt ?? null;

  // The words change when a limit resets: the moment itself is the requirement.
  useEffect(() => {
    if (resetsAt === null) return;
    const ms = resetsAt * 1000 - Date.now();
    if (ms <= 0) return;
    return after(Math.min(MAX_DELAY_MS, Math.max(50, ms)), rerender);
  }, [resetsAt]);

  if (!notice) return null;
  const failure = chat.state.failure;
  const prompts = failure?.kind === "turn" ? failure.prompts : [];
  const run: Record<Action, NoticeAction> = {
    retry: {
      label: "Retry",
      title: "Send “continue”",
      onClick: () => {
        chat.send("continue");
        composer.focus();
      },
    },
    edit: {
      label: "Edit",
      title: "Edit in the box (↑)",
      onClick: () => {
        const text = prompts.join("\n\n");
        const box = composer.text();
        // Already back (a second Edit, or ↑'s recall): typed over itself, only the caret moves after it.
        if (box === text || box.startsWith(text + "\n\n")) composer.replace(0, text.length, text);
        else composer.replace(0, 0, text + (box ? "\n\n" : ""));
      },
    },
  };
  const actions = notice.actions.map((a) => ({ ...run[a], primary: a === notice.primary, data: { "data-chat-failure-action": a } }));
  return (
    <Notice
      tone={notice.tone}
      actions={actions}
      data-chat-error
      data-chat-failure={notice.kind}
      data-chat-failure-reset={notice.resetsAt ?? undefined}
    >
      {notice.text}
      {notice.detail && <NoticeDetail text={notice.detail} title={notice.title} data-chat-failure-detail />}
    </Notice>
  );
}
