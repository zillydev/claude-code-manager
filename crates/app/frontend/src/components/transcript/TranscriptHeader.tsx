import { useEffect, useState, type ReactNode } from "react";
import type { RenderedSession, SessionStats, Provider } from "../../types";
import { copyText } from "../../lib/clipboard";
import { resumeCommand } from "../../lib/provider";
import { contextTokensOf } from "../../lib/dock";
import Dropdown, { menuItemClass } from "../Dropdown";
import { GitFork } from "lucide-react";
import { DEFAULT_MODE, MODES, type AppearanceMode } from "../../lib/appearance";
import { onEscape } from "../../lib/escStack";
import { SessionHeading } from "../SessionHeading";
import { effortSummary, shortModel } from "../../lib/modelLabel";
import { shortenHome } from "../../lib/fileLink";
import { useFlash } from "../../hooks/useFlash";

/** The transcript's header bar: the session's heading, its Tree / mode / Details controls and the Details popover. */
export function TranscriptHeader({
  session,
  name,
  prompt,
  note,
  visible,
  onViewTree,
  mode,
  setMode,
  tabs,
}: {
  session: RenderedSession;
  name: string;
  prompt: string | null;
  note: string | null | undefined;
  visible: boolean;
  onViewTree?: (() => void) | null;
  mode: AppearanceMode;
  setMode: (id: string) => void;
  tabs?: ReactNode;
}) {
  // The Details popover starts closed in every window and is never saved; a session switch or the Terminal tab closes it.
  const [detailsFor, setDetailsFor] = useState<string | null>(null);
  const detailsOpen = visible && detailsFor === session.id;
  const toggleDetails = () => setDetailsFor(detailsOpen ? null : session.id);
  useEffect(() => {
    if (!visible) setDetailsFor(null);
  }, [visible]);
  useEffect(() => {
    if (!detailsOpen) return;
    const onDown = (e: MouseEvent) => {
      const t = e.target as Element | null;
      if (!t?.closest("[data-details-popover], [data-details-toggle]")) setDetailsFor(null);
    };
    window.addEventListener("mousedown", onDown);
    const pop = onEscape(() => setDetailsFor(null));
    return () => {
      window.removeEventListener("mousedown", onDown);
      pop();
    };
  }, [detailsOpen]);

  const { stats } = session;

  return (
    <div className="relative flex flex-wrap items-center gap-x-3 gap-y-2 px-4 py-2.5 border-b border-[var(--color-border)] bg-[var(--color-surface)] shrink-0">
      <SessionHeading
        provider={session.provider}
        project={session.project_label}
        title={name}
        subtitle={prompt ? `› ${prompt}` : undefined}
      />
      <div className="ml-auto flex flex-wrap justify-end gap-2 items-center">
        {onViewTree && (
          <button
            onClick={onViewTree}
            className="flex items-center gap-1 text-xs px-2 py-1 rounded border border-[var(--color-border)] text-[var(--color-text-dim)] hover:border-[var(--color-accent)] hover:text-[var(--color-accent)] transition-colors"
            title="View this session's fork/copy lineage"
          >
            <GitFork size={12} strokeWidth={1.75} /> Tree
          </button>
        )}
        <ModeMenu mode={mode} setMode={setMode} />
        <button
          data-details-toggle
          onClick={toggleDetails}
          title="This session's id, folder, models, context and note"
          className={`text-xs px-2 py-1 rounded border cursor-pointer ${
            detailsOpen
              ? "border-[var(--color-accent)] text-[var(--color-accent)]"
              : "border-[var(--color-border)] text-[var(--color-text-dim)]"
          } hover:border-[var(--color-accent)] transition-colors`}
        >
          Details
        </button>
        {tabs}
      </div>
      {detailsOpen && (
        <div data-details-popover className="chat-popover absolute right-3 top-full mt-1">
          <StatsPanel stats={stats} eventCount={session.event_count} sessionId={session.id} provider={session.provider} />
          {note && (
            <div className="bg-[var(--color-surface)] px-4 py-2 text-xs text-[var(--color-text-dim)] whitespace-pre-wrap break-words">
              <span className="text-[var(--color-text)] font-medium">Note:</span> {note}
            </div>
          )}
        </div>
      )}
    </div>
  );
}

function ModeMenu({ mode, setMode }: { mode: AppearanceMode; setMode: (id: string) => void }) {
  return (
    <Dropdown
      align="right"
      title="Appearance mode (⌘⇧D)"
      trigger={mode.name}
      triggerClassName={`text-xs px-2 py-1 rounded border ${
        mode !== DEFAULT_MODE
          ? "border-[var(--color-accent)] text-[var(--color-accent)]"
          : "border-[var(--color-border)] text-[var(--color-text-dim)]"
      } hover:border-[var(--color-accent)] transition-colors whitespace-nowrap`}
    >
      {(close) => (
        <div className="w-64">
          {MODES.map((m) => (
            <button
              key={m.id}
              role="menuitem"
              className={`${menuItemClass} flex items-baseline gap-2`}
              onClick={() => {
                setMode(m.id);
                close();
              }}
            >
              <span className={m === mode ? "" : "opacity-0"}>✓</span>
              <span className="min-w-0">
                <span className="block text-[var(--color-text)]">{m.name}</span>
                <span className="block text-[10px] text-[var(--color-text-dim)]">{m.description}</span>
              </span>
            </button>
          ))}
        </div>
      )}
    </Dropdown>
  );
}

function StatsPanel({
  stats,
  eventCount,
  sessionId,
  provider,
}: {
  stats: SessionStats;
  eventCount: number;
  sessionId: string;
  provider: Provider;
}) {
  const totalTokens =
    stats.tokens.input +
    stats.tokens.output +
    stats.tokens.cache_creation;
  const [copied, flashCopied] = useFlash<true>(1200);
  const resumeCmd = resumeCommand(provider, sessionId);
  const context = contextTokensOf(stats);
  // Antigravity reports no cache writes, so its sessions leave the figure out instead of showing a zero.
  const cacheWrites = provider === "agy" && stats.tokens.cache_creation === 0 ? "" : ` · ${compact(stats.tokens.cache_creation)} cache-w`;
  const copyResume = () =>
    copyText(resumeCmd).then(
      () => flashCopied(true),
      (err) => console.error("copy resume failed:", err),
    );

  return (
    <div className="px-4 py-3 border-b border-[var(--color-border)] bg-[var(--color-surface)] text-xs shrink-0">
      <div className="grid gap-y-1 items-baseline" style={{ gridTemplateColumns: "auto 1fr" }}>
        <span className="text-[var(--color-text-dim)] opacity-80 pr-3 text-right">session</span>
        <span className="flex items-center gap-2 min-w-0">
          <span className="text-[var(--color-text)] font-mono truncate">{sessionId}</span>
          <button
            onClick={copyResume}
            title={`Copy: ${resumeCmd}`}
            className="shrink-0 text-[10px] px-1.5 py-0.5 rounded border border-[var(--color-border)] text-[var(--color-text-dim)] hover:border-[var(--color-accent)] hover:text-[var(--color-accent)] transition-colors"
          >
            {copied ? "copied ✓" : "copy resume"}
          </button>
        </span>
        {stats.cwd && (
          <>
            <span className="text-[var(--color-text-dim)] opacity-80 pr-3 text-right">cwd</span>
            <span className="text-[var(--color-text)] font-mono">{shortenHome(stats.cwd)}</span>
          </>
        )}
        {stats.git_branch && (
          <>
            <span className="text-[var(--color-text-dim)] opacity-80 pr-3 text-right">branch</span>
            <span className="text-[var(--color-accent)] font-mono">{stats.git_branch}</span>
          </>
        )}
        {stats.models.length > 0 && (
          <>
            <span className="text-[var(--color-text-dim)] opacity-80 pr-3 text-right">model</span>
            <span className="flex flex-wrap gap-x-3">
              {stats.models.map((m) => {
                const efforts = effortSummary(m);
                return (
                  <span key={m.model}>
                    <span className="text-[var(--color-assistant)] font-mono">{shortModel(m.model)}</span>
                    <span className="text-[var(--color-text-dim)]"> ×{m.turn_count}</span>
                    {efforts && <span className="text-[var(--color-text-dim)]"> ({efforts})</span>}
                  </span>
                );
              })}
            </span>
          </>
        )}
        {context !== null && (
          <>
            <span className="text-[var(--color-text-dim)] opacity-80 pr-3 text-right">context</span>
            <span>
              <span className="text-[var(--color-text)]">{compact(context)} tokens</span>
              <span className="text-[var(--color-text-dim)] ml-3">current window size</span>
            </span>
          </>
        )}
        <>
          <span className="text-[var(--color-text-dim)] opacity-80 pr-3 text-right">lifetime</span>
          <span>
            <span className="text-[var(--color-text)]">{compact(totalTokens)} processed</span>
            <span className="text-[var(--color-text-dim)] ml-3">
              {compact(stats.tokens.input)} in · {compact(stats.tokens.output)} out{cacheWrites} · {compact(stats.tokens.cache_read)} cache-r
            </span>
          </span>
        </>
        <>
          <span className="text-[var(--color-text-dim)] opacity-80 pr-3 text-right">duration</span>
          <span className="text-[var(--color-text)]">
            {stats.duration_secs != null ? formatDuration(stats.duration_secs) : "—"}
            <span className="text-[var(--color-text-dim)] ml-3">{eventCount} events</span>
          </span>
        </>
      </div>
    </div>
  );
}

function formatDuration(secs: number): string {
  if (secs < 60) return `${secs}s`;
  if (secs < 3600) return `${Math.floor(secs / 60)}m`;
  const h = Math.floor(secs / 3600);
  const m = Math.floor((secs % 3600) / 60);
  return m > 0 ? `${h}h ${m}m` : `${h}h`;
}

function compact(n: number): string {
  if (n < 1000) return `${n}`;
  if (n < 1_000_000) return `${Math.floor(n / 1000)}k`;
  return `${(n / 1_000_000).toFixed(1)}M`;
}
