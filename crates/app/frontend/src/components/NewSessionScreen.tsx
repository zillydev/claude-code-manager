import { useEffect, useRef, useState, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Folder, GitBranch } from "lucide-react";
import type { SessionSummary } from "../types";
import { drafts, folderDraftKey } from "../lib/drafts";
import { picks } from "../lib/modelStore";
import { shortenHome } from "../lib/fileLink";
import { sessionUpdatedAt } from "../lib/sessions";
import { sessionTitle } from "../lib/sessionMeta";
import { useSessionMeta } from "../hooks/useSessionMeta";
import { relativeTime } from "./Sidebar";

/** A folder's recent Claude Code sessions, newest first: the start screen's list. */
export function recentIn(sessions: SessionSummary[], cwd: string | null, limit = 5): SessionSummary[] {
  if (!cwd) return [];
  return sessions
    .filter((s) => s.provider === "claude" && s.cwd === cwd)
    .sort((a, b) => sessionUpdatedAt(b, null) - sessionUpdatedAt(a, null))
    .slice(0, limit);
}

/** A new Claude Code session before its first message: the composer in the middle, the folder's facts above and its
 *  recent sessions below. The composer stays one element, so the first send moves it to the bottom without a remount. */
export default function NewSessionScreen({
  sessionId,
  project,
  cwd,
  sessions,
  onOpen,
  live,
  footer,
  started,
}: {
  sessionId: string;
  project: string;
  cwd: string | null;
  sessions: SessionSummary[];
  onOpen: (s: SessionSummary) => void;
  live: ReactNode;
  footer: ReactNode;
  started: boolean;
}) {
  const [branch, setBranch] = useState<string | null>(null);
  useEffect(() => {
    if (!cwd) return;
    let on = true;
    invoke<string | null>("folder_branch", { cwd })
      .then((b) => on && setBranch(b))
      .catch(() => {});
    return () => {
      on = false;
    };
  }, [cwd]);

  // A draft left unsent, and a model picked for it, wait with the folder for its next new session.
  const startedRef = useRef(started);
  startedRef.current = started;
  useEffect(() => {
    if (!cwd) return;
    drafts.move(folderDraftKey(cwd), sessionId);
    picks.move(folderDraftKey(cwd), sessionId);
    return () => {
      if (startedRef.current) return;
      drafts.returnToBox(folderDraftKey(cwd), [drafts.text(sessionId)]);
      drafts.set(sessionId, "");
      picks.move(sessionId, folderDraftKey(cwd));
    };
  }, [cwd, sessionId]);

  const recent = recentIn(sessions, cwd);
  const { meta } = useSessionMeta();
  const open = (s: SessionSummary) => {
    drafts.move(sessionId, s.id);
    picks.move(sessionId, s.id);
    onOpen(s);
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col [container-type:size]">
      {/* Reversed, so a growing live turn keeps the reader at its bottom, and the facts sit at the bottom of their half. */}
      <div className="flex min-h-0 flex-1 flex-col-reverse overflow-y-auto py-4">
        <div>
          {!started && (
            <div className="chat-col px-5 pb-3">
              <div className="text-lg text-[var(--color-text)]">
                New session in <span className="text-[var(--color-accent)]">{project}</span>
              </div>
              <div className="mt-1 flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-[var(--color-text-dim)]">
                {cwd && (
                  <span className="flex items-center gap-1 font-mono">
                    <Folder size={12} /> {shortenHome(cwd)}
                  </span>
                )}
                {branch && (
                  <span data-new-session-branch className="flex items-center gap-1 font-mono text-[var(--color-accent)]">
                    <GitBranch size={12} /> {branch}
                  </span>
                )}
              </div>
            </div>
          )}
          <div className="chat-col px-4">{live}</div>
        </div>
      </div>
      {footer}
      {!started && (
        <div className="min-h-0 flex-1 overflow-y-auto">
          {recent.length > 0 && (
            <div className="chat-col px-5 pt-3">
              <div className="mb-1 px-1 text-xs text-[var(--color-text-dim)]">Recent in this folder</div>
              {recent.map((s) => (
                <button
                  key={s.id}
                  type="button"
                  data-recent-session={s.id}
                  onClick={() => open(s)}
                  className="flex w-full cursor-pointer items-center gap-3 rounded px-1 py-1 text-left text-sm hover:bg-[var(--color-surface-hover)]"
                >
                  <span className="min-w-0 flex-1 truncate text-[var(--color-text)]">{sessionTitle(meta, s.id, s.title)}</span>
                  <span className="shrink-0 text-xs text-[var(--color-text-dim)]" data-clock="">
                    {relativeTime(sessionUpdatedAt(s, null))}
                  </span>
                </button>
              ))}
            </div>
          )}
        </div>
      )}
    </div>
  );
}
