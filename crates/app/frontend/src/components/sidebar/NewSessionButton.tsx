import { useState } from "react";
import { ChevronDown } from "lucide-react";
import type { Provider } from "../../types";
import Spinner from "../Spinner";
import Dropdown, { menuItemClass } from "../Dropdown";
import { providerFullName, providerName } from "../../lib/provider";
import { checkAgyBinary, type AgyBinary } from "../../lib/agyBinary";
import { useSessionMeta } from "../../hooks/useSessionMeta";
import { useConfig } from "../../hooks/useConfig";
import { useEscape } from "../../lib/escStack";
import { shortenHome } from "../../lib/fileLink";

/** The `+ New` split button and its popover for a directory to start the session in. */
export default function NewSessionButton({
  selectedCwd,
  tagFilter,
  onNewSession,
  onOpenSettings,
}: {
  /** The concrete cwd the project filter implies, offered as a one-click start. */
  selectedCwd: string | null;
  tagFilter: Set<string>;
  onNewSession: (cwd: string, provider: Provider) => Promise<string>;
  onOpenSettings: () => void;
}) {
  const { setSessionTags } = useSessionMeta();
  const { config, setConfig } = useConfig();
  // The CLI `+ New` starts: the last one picked from its menu.
  const newProvider: Provider = config.ui.defaultNewProvider === "agy" ? "agy" : "claude";
  const [agyBinary, setAgyBinary] = useState<AgyBinary | null>(null);
  const agyPath = config.sessions.agy.binaryPath;
  const checkAgy = () => {
    checkAgyBinary(agyPath)
      .then(setAgyBinary)
      .catch(() => {});
  };
  const agyMissing = !!agyBinary && !agyBinary.path;
  const [newOpen, setNewOpen] = useState(false);
  useEscape(() => setNewOpen(false), newOpen);
  const [newPath, setNewPath] = useState("");
  const [newErr, setNewErr] = useState<string | null>(null);
  const [creating, setCreating] = useState(false);

  const createSession = async (cwd: string) => {
    const c = cwd.trim();
    if (!c) return;
    setCreating(true);
    try {
      const id = await onNewSession(c, newProvider);
      // Inherit the active tag filter. Without this a session created while
      // filtering is instantly invisible — it carries no tags, so it can't match
      // the filter you're looking at. Safe before claude writes the file: the
      // meta store is keyed by session id, separate from the `.jsonl`.
      if (tagFilter.size > 0) setSessionTags(id, [...tagFilter]);
      setNewOpen(false);
      setNewPath("");
      setNewErr(null);
    } catch (e) {
      setNewErr(String(e));
    } finally {
      setCreating(false);
    }
  };

  return (
    <>
      <div className="inline-flex shrink-0 whitespace-nowrap rounded overflow-hidden bg-[var(--color-accent-emphasis)] text-white text-xs">
        <button
          onClick={() => {
            if (!newOpen && newProvider === "agy") checkAgy();
            setNewOpen((o) => !o);
          }}
          className="px-1.5 py-1 hover:bg-white/10"
          title={`New ${providerFullName(newProvider)} session`}
        >
          + {providerName(newProvider)}
        </button>
        <span className="w-px bg-white/25" />
        <Dropdown
          fullWidth
          trigger={<ChevronDown size={11} />}
          title="Start a session with…"
          triggerClassName="h-full flex items-center px-0.5 py-1 hover:bg-white/10"
          // The menu and the new-session popover share the slot under this row; the popover would cover it.
          onOpenChange={(o) => {
            if (!o) return;
            checkAgy();
            setNewOpen(false);
          }}
        >
          {(close) => (
            <div className="text-[var(--color-text)]">
              {(["claude", "agy"] as const).map((p) => (
                <button
                  key={p}
                  role="menuitem"
                  className={menuItemClass}
                  onClick={() => {
                    close();
                    if (p !== newProvider) setConfig({ ui: { defaultNewProvider: p } });
                    setNewErr(null);
                    setNewOpen(true);
                  }}
                >
                  New {providerName(p)} session…
                  {p === "agy" && agyMissing && <span className="text-[var(--color-text-dim)]"> (not found)</span>}
                </button>
              ))}
              {agyMissing && (
                <button
                  role="menuitem"
                  className={`${menuItemClass} text-[var(--color-text-dim)]`}
                  onClick={() => {
                    close();
                    onOpenSettings();
                  }}
                >
                  Settings…
                </button>
              )}
            </div>
          )}
        </Dropdown>
      </div>
      {newOpen && (
        <div className="absolute top-full left-0 right-0 mt-1 z-[var(--z-menu)] p-2 rounded border border-[var(--color-border)] bg-[var(--color-surface)] shadow-lg space-y-2">
          {newProvider === "agy" && agyMissing && (
            <div className="text-[10px] text-[var(--color-text-dim)] leading-relaxed">
              agy isn't installed where the app looks.{" "}
              <button onClick={onOpenSettings} className="text-[var(--color-accent)] hover:underline">
                Settings…
              </button>
            </div>
          )}
          {selectedCwd && (
            <button
              onClick={() => createSession(selectedCwd)}
              disabled={creating}
              className="w-full text-left text-xs px-2 py-1 rounded bg-[var(--color-bg)] border border-[var(--color-border)] hover:border-[var(--color-accent)] truncate disabled:opacity-50"
              title={selectedCwd}
            >
              New {providerName(newProvider)} in {shortenHome(selectedCwd)}
            </button>
          )}
          <div className="flex gap-1">
            <input
              type="text"
              autoFocus
              value={newPath}
              onChange={(e) => setNewPath(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") createSession(newPath);
              }}
              placeholder="paste a directory path…"
              className="flex-1 bg-[var(--color-bg)] text-[var(--color-text)] text-xs px-2 py-1 rounded border border-[var(--color-border)] outline-none focus:border-[var(--color-accent)]"
            />
            <button
              onClick={() => createSession(newPath)}
              disabled={!newPath.trim() || creating}
              className="text-xs px-2 py-1 rounded bg-[var(--color-accent-emphasis)] text-white disabled:opacity-40 inline-flex items-center gap-1.5"
            >
              {creating && <Spinner />}
              Create
            </button>
          </div>
          {newErr && <div className="text-[var(--color-error)] text-[10px]">{newErr}</div>}
        </div>
      )}
    </>
  );
}
