import { useEffect, useMemo, useState, type ReactNode } from "react";
import { useEscape } from "../lib/escStack";
import { useBackdropDismiss } from "../hooks/useBackdropDismiss";
import { getVersion } from "@tauri-apps/api/app";
import { openUrl } from "@tauri-apps/plugin-opener";
import { useConfig } from "../hooks/useConfig";
import { THEME_LIST, UI_FONTS, MONO_FONTS, type AgySettings } from "../lib/config";
import { checkAgyBinary, type AgyBinary } from "../lib/agyBinary";
import { DEFAULT_MODE, MODES, modeById } from "../lib/appearance";
import { useSessions } from "../hooks/useSessions";
import { useUpdateAvailable } from "../hooks/useUpdateAvailable";
import { matchProjectGroups, projectGroups } from "../lib/filterMatch";
import Dropdown from "./Dropdown";
import FilterMenu, { type MenuItem } from "./FilterMenu";
import { ReleaseLink, UpgradeCommand } from "./UpdateNote";
import { REPO_URL, releaseUrl } from "../lib/repo";

/** Settings overlay: theme, typography, and behavior defaults. Controls apply live and
 *  broadcast to other windows, except Details, which changes only this window. */
export default function Settings({ onClose }: { onClose: () => void }) {
  const { config, setConfig } = useConfig();
  const t = config.typography;
  const ui = config.ui;
  const defaultMode = modeById(config.appearance.defaultMode);
  // The same session list the sidebar groups — served from the shared cache,
  // so opening Settings costs no extra scan.
  const { sessions } = useSessions();
  // Read from the bundle rather than hardcoded, so it can't drift from the
  // build someone is actually running when they report a problem.
  const [version, setVersion] = useState<string | null>(null);
  const latest = useUpdateAvailable();
  useEffect(() => {
    getVersion()
      .then(setVersion)
      .catch(() => {});
  }, []);
  const groups = useMemo(() => projectGroups(sessions), [sessions]);
  const defaultProjectLabel = useMemo(() => {
    const v = ui.defaultProject;
    if (v.startsWith("name:")) return v.slice(5);
    if (v.startsWith("dir:")) return v.slice(4).replace(/^\/Users\/[^/]+/, "~");
    return "None";
  }, [ui.defaultProject]);

  useEscape(onClose);

  const stepBtn =
    "w-6 h-6 rounded border border-[var(--color-border)] text-[var(--color-text-dim)] hover:border-[var(--color-accent)] hover:text-[var(--color-accent)]";

  const backdrop = useBackdropDismiss(onClose);
  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/50"
      {...backdrop}
    >
      <div
        className="w-full max-w-md max-h-[85vh] overflow-auto rounded-lg border border-[var(--color-border)] bg-[var(--color-surface)] p-4 shadow-xl space-y-4"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex items-center justify-between">
          <span className="text-sm font-medium text-[var(--color-text)]">Settings</span>
          <button
            onClick={onClose}
            className="text-[var(--color-text-dim)] hover:text-[var(--color-text)]"
          >
            ×
          </button>
        </div>

        <Section title="Theme">
          <div className="flex gap-2">
            {THEME_LIST.map((th) => (
              <button
                key={th.key}
                onClick={() => setConfig({ theme: th.key })}
                className={`flex-1 text-xs px-3 py-2 rounded border ${
                  config.theme === th.key
                    ? "border-[var(--color-accent)] text-[var(--color-accent)]"
                    : "border-[var(--color-border)] text-[var(--color-text-dim)] hover:border-[var(--color-accent)]"
                }`}
              >
                {th.label}
              </button>
            ))}
          </div>
        </Section>

        <Section title="Typography">
          <Row label="Font size">
            <div className="flex items-center gap-2">
              <button
                onClick={() => setConfig({ typography: { fontSize: Math.max(12, t.fontSize - 1) } })}
                className={stepBtn}
              >
                −
              </button>
              <span className="text-xs w-10 text-center text-[var(--color-text)]">
                {t.fontSize}px
              </span>
              <button
                onClick={() => setConfig({ typography: { fontSize: Math.min(18, t.fontSize + 1) } })}
                className={stepBtn}
              >
                +
              </button>
            </div>
          </Row>
          <Row label="Density">
            <Toggle2
              value={t.density}
              options={[
                ["comfortable", "Comfortable"],
                ["compact", "Compact"],
              ]}
              onChange={(v) => setConfig({ typography: { density: v as "comfortable" | "compact" } })}
            />
          </Row>
          <Row label="UI font">
            <FontSelect
              value={t.uiFont}
              presets={UI_FONTS}
              onChange={(v) => setConfig({ typography: { uiFont: v } })}
            />
          </Row>
          <Row label="Mono font">
            <FontSelect
              value={t.monoFont}
              presets={MONO_FONTS}
              onChange={(v) => setConfig({ typography: { monoFont: v } })}
            />
          </Row>
        </Section>

        <Section title="Behavior">
          <Row label="Default tab on launch">
            <Toggle2
              value={ui.defaultTab}
              options={[
                ["manager", "Manager"],
                ["terminal", "Terminal"],
              ]}
              onChange={(v) => setConfig({ ui: { defaultTab: v as "manager" | "terminal" } })}
            />
          </Row>
          <Row label="Default project on launch">
            <Dropdown
              align="right"
              trigger={defaultProjectLabel}
              title="Sidebar starts filtered to this project"
              triggerClassName={`text-xs px-1.5 py-1 rounded border outline-none max-w-48 truncate ${
                ui.defaultProject
                  ? "border-[var(--color-accent)] text-[var(--color-accent)]"
                  : "border-[var(--color-border)] text-[var(--color-text)] bg-[var(--color-bg)]"
              }`}
            >
              {(close) => (
                <FilterMenu
                  close={close}
                  search={{ placeholder: "Filter projects…" }}
                  empty="No projects match"
                  items={(q) => {
                    const out: MenuItem[] = [];
                    if (!q.trim()) {
                      out.push({
                        key: "__none__",
                        node: "None",
                        selected: ui.defaultProject === "",
                        onSelect: () => {
                          setConfig({ ui: { defaultProject: "" } });
                          close();
                        },
                      });
                    }
                    for (const g of matchProjectGroups(groups, q)) {
                      const pick = (value: string) => () => {
                        setConfig({ ui: { defaultProject: value } });
                        close();
                      };
                      if (g.cwds.length > 1) {
                        g.cwds.forEach((c, i) => {
                          out.push({
                            key: `dir:${c}`,
                            node: c.replace(/^\/Users\/[^/]+/, "~"),
                            title: c,
                            section: i === 0 ? g.name : undefined,
                            selected: ui.defaultProject === `dir:${c}`,
                            onSelect: pick(`dir:${c}`),
                          });
                        });
                      } else {
                        out.push({
                          key: `name:${g.name}`,
                          node: g.name,
                          title: g.cwds[0],
                          selected: ui.defaultProject === `name:${g.name}`,
                          onSelect: pick(`name:${g.name}`),
                        });
                      }
                    }
                    return out;
                  }}
                />
              )}
            </Dropdown>
          </Row>
          <Row label="Default mode for new windows">
            <Dropdown
              align="right"
              trigger={defaultMode.name}
              title="The appearance mode a new window starts in"
              triggerClassName={`text-xs px-1.5 py-1 rounded border outline-none max-w-48 truncate ${
                defaultMode !== DEFAULT_MODE
                  ? "border-[var(--color-accent)] text-[var(--color-accent)]"
                  : "border-[var(--color-border)] text-[var(--color-text)] bg-[var(--color-bg)]"
              }`}
            >
              {(close) => (
                <FilterMenu
                  close={close}
                  empty="—"
                  items={() =>
                    MODES.map((m) => ({
                      key: m.id,
                      node: m.name,
                      title: m.description,
                      selected: m === defaultMode,
                      onSelect: () => {
                        setConfig({ appearance: { defaultMode: m.id } });
                        close();
                      },
                    }))
                  }
                />
              )}
            </Dropdown>
          </Row>
          <Row label="Reading column">
            <Toggle2
              value={ui.readingColumn}
              options={[
                ["centred", "Centred"],
                ["wide", "Wide"],
              ]}
              onChange={(v) => setConfig({ ui: { readingColumn: v as "centred" | "wide" } })}
            />
          </Row>
          <div className="text-[10px] text-[var(--color-text-dim)] leading-relaxed">
            Centred keeps a chat session's messages and the box you type in to one column of comfortable reading width; Wide uses the whole pane.
          </div>
          <CheckRow
            label="Start with sidebar collapsed"
            checked={ui.sidebarCollapsed}
            onChange={(v) => setConfig({ ui: { sidebarCollapsed: v } })}
          />
        </Section>

        <Section title="Sessions">
          <SubHeader>Claude Code</SubHeader>
          <CheckRow
            label="Skip even protected permission prompts"
            checked={config.sessions.evenMoreDangerouslySkipPermissions}
            onChange={(v) => setConfig({ sessions: { evenMoreDangerouslySkipPermissions: v } })}
          />
          <div className="text-[10px] text-[var(--color-text-dim)] leading-relaxed">
            Starts sessions in the app's terminal with{" "}
            <code>CLAUDE_CODE_EVEN_MORE_DANGEROUSLY_SKIP_PERMISSIONS=1</code>, so in bypass permissions
            mode Claude Code no longer stops to ask about commands it can't rule out as dangerous, such
            as some <code>rm</code> commands. Set it here because an app opened from the Dock or Finder
            never reads your shell profile. Applies to sessions started after the change.
          </div>
          <CheckRow
            label="Chat pane (experimental)"
            checked={config.sessions.chatPaneEnabled}
            onChange={(v) => setConfig({ sessions: { chatPaneEnabled: v } })}
          />
          <div className="text-[10px] text-[var(--color-text-dim)] leading-relaxed">
            Drive Claude Code sessions from a composer under the Manager view instead of the Terminal
            tab, and open + New Claude Code sessions there. Off, the Manager view only reads
            sessions and + New opens the Terminal tab.
          </div>
          {config.sessions.chatPaneEnabled && (
            <>
              <CheckRow
                label="Keep what chat sessions send and receive"
                checked={config.sessions.captureChats}
                onChange={(v) => setConfig({ sessions: { captureChats: v } })}
              />
              <div className="text-[10px] text-[var(--color-text-dim)] leading-relaxed">
                Keeps everything chat sessions send and receive: your prompts, Claude's replies, and tool
                input and output, including file contents and command output. One file per run of a
                session in <code>~/.config/claude-code-manager/captures</code> (<code>&lt;id&gt;.jsonl</code>,{" "}
                <code>&lt;id&gt;.2.jsonl</code>, …): the first 2 MB of each, 50 MB in all, the oldest removed
                first. Starts with a session's next start of <code>claude</code>; off stops it at once and
                leaves the kept files. <code>scripts/capture-export</code> removes your name, email and home
                path from one, not the prompts or code.
              </div>
            </>
          )}
          <SubHeader>Antigravity (agy)</SubHeader>
          <AgySection />
        </Section>

        <Section title="Integrations">
          <CheckRow
            label="Publish session status"
            checked={config.integrations.publishStatus}
            onChange={(v) => setConfig({ integrations: { publishStatus: v } })}
          />
          <div className="text-[10px] text-[var(--color-text-dim)] leading-relaxed">
            Writes live session state (running / unread / idle) to{" "}
            <code>
              {import.meta.env.DEV ? "session-status.dev.json" : "session-status.json"}
            </code>{" "}
            in the config folder, for other tools to read. Removed when switched off.
            {import.meta.env.DEV && " A dev build writes its own file so it can't disturb the installed app's."}
          </div>
        </Section>

        <Section title="About">
          <Row label="Version">
            <span className="text-xs tabular-nums text-[var(--color-text-dim)]">
              {version ?? "…"}
            </span>
          </Row>
          {latest && (
            <>
              <Row label="Update available">
                <ReleaseLink version={latest} />
              </Row>
              <UpgradeCommand />
            </>
          )}
          <div className="flex gap-2">
            <LinkButton href={REPO_URL}>GitHub</LinkButton>
            {/* Deep-links to THIS build's notes, not just the latest. */}
            <LinkButton href={version ? releaseUrl(version) : `${REPO_URL}/releases`}>
              Release notes
            </LinkButton>
            <LinkButton href={`${REPO_URL}/issues/new`}>Report an issue</LinkButton>
          </div>
        </Section>
      </div>
    </div>
  );
}

function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <div className="space-y-2 border-t border-[var(--color-border)] pt-3">
      <div className="text-[10px] uppercase tracking-wide text-[var(--color-text-dim)]">{title}</div>
      {children}
    </div>
  );
}

function SubHeader({ children }: { children: ReactNode }) {
  return <div className="text-xs font-medium text-[var(--color-text)] pt-1">{children}</div>;
}

function Row({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="flex items-center justify-between gap-3">
      <span className="text-xs text-[var(--color-text)]">{label}</span>
      {children}
    </div>
  );
}

function Toggle2({
  value,
  options,
  onChange,
}: {
  value: string;
  options: [string, string][];
  onChange: (v: string) => void;
}) {
  return (
    <div className="flex rounded border border-[var(--color-border)] overflow-hidden text-xs">
      {options.map(([val, label]) => (
        <button
          key={val}
          onClick={() => onChange(val)}
          className={`px-2 py-1 ${
            value === val
              ? "bg-[var(--color-accent-emphasis)] text-white"
              : "text-[var(--color-text-dim)] hover:text-[var(--color-text)]"
          }`}
        >
          {label}
        </button>
      ))}
    </div>
  );
}

function CheckRow({
  label,
  checked,
  disabled,
  onChange,
}: {
  label: string;
  checked: boolean;
  disabled?: boolean;
  onChange: (v: boolean) => void;
}) {
  return (
    <label className="flex items-center justify-between text-xs cursor-pointer text-[var(--color-text)]">
      <span>{label}</span>
      <input
        type="checkbox"
        checked={checked}
        disabled={disabled}
        onChange={(e) => onChange(e.target.checked)}
      />
    </label>
  );
}

/** A preset dropdown plus a "Custom…" free-text field. The stored value is a
 *  preset key, or an arbitrary font-family string when custom. */
function FontSelect({
  value,
  presets,
  onChange,
}: {
  value: string;
  presets: { key: string; label: string; stack: string }[];
  onChange: (v: string) => void;
}) {
  const preset = presets.find((p) => p.key === value);
  return (
    <div className="flex flex-col gap-1 items-end">
      <Dropdown
        align="right"
        trigger={preset ? preset.label : value || "Custom…"}
        title="Font"
        triggerClassName="text-xs px-1.5 py-1 rounded border border-[var(--color-border)] text-[var(--color-text)] bg-[var(--color-bg)] outline-none max-w-48 truncate"
      >
        {(close) => (
          <FilterMenu
            close={close}
            empty="—"
            items={() => [
              ...presets.map((p) => ({
                key: p.key,
                // Each option previews itself — picking a font by name alone
                // means installing-and-checking to find out what it looks like.
                node: <span style={{ fontFamily: p.stack }}>{p.label}</span>,
                selected: value === p.key,
                onSelect: () => {
                  onChange(p.key);
                  close();
                },
              })),
              {
                key: "__custom__",
                node: "Custom…",
                selected: !preset,
                onSelect: () => {
                  // "" drops out of the presets, which reveals the family input.
                  onChange("");
                  close();
                },
              },
            ]}
          />
        )}
      </Dropdown>
      {!preset && (
        <input
          type="text"
          autoFocus
          value={value}
          placeholder="Font family name"
          onChange={(e) => onChange(e.target.value)}
          className="text-xs bg-[var(--color-bg)] text-[var(--color-text)] border border-[var(--color-border)] rounded px-1.5 py-1 w-44 outline-none focus:border-[var(--color-accent)]"
        />
      )}
    </div>
  );
}

/** Opens in the user's browser, not in the webview — an external page inside
 *  the app window would have no way back. */
function LinkButton({ href, children }: { href: string; children: ReactNode }) {
  return (
    <button
      onClick={() => openUrl(href).catch((e) => console.error("openUrl failed:", e))}
      title={href}
      className="flex items-center gap-1.5 text-xs px-2 py-1 rounded border border-[var(--color-border)] text-[var(--color-text-dim)] hover:border-[var(--color-accent)] hover:text-[var(--color-accent)] transition-colors"
    >
      {children}
    </button>
  );
}

const AGY_MODES: [AgySettings["executionMode"], string][] = [
  ["default", "Saved"],
  ["auto", "Auto"],
  ["accept-edits", "Accept edits"],
  ["plan", "Plan"],
];

/** Settings → Sessions → Antigravity (agy): the flags every `agy` the app starts gets. */
function AgySection() {
  const { config, setConfig } = useConfig();
  const agy = config.sessions.agy;
  const set = (p: Partial<AgySettings>) => setConfig({ sessions: { agy: p } });
  // Typed into locally and saved on blur or Enter, so a half-typed path never reaches a launch.
  const [draft, setDraft] = useState(agy.binaryPath);
  useEffect(() => setDraft(agy.binaryPath), [agy.binaryPath]);
  const [binary, setBinary] = useState<AgyBinary | null>(null);
  useEffect(() => {
    let live = true;
    checkAgyBinary(agy.binaryPath).then((b) => live && setBinary(b)).catch(() => {});
    return () => {
      live = false;
    };
  }, [agy.binaryPath]);
  const commit = () => {
    if (draft.trim() !== agy.binaryPath) set({ binaryPath: draft.trim() });
  };

  return (
    <>
      <Row label="Execution mode">
        <div className="flex rounded border border-[var(--color-border)] overflow-hidden text-xs">
          {AGY_MODES.map(([val, label]) => (
            <button
              key={val}
              onClick={() => set({ executionMode: val })}
              className={`px-2 py-1 ${
                agy.executionMode === val
                  ? "bg-[var(--color-accent-emphasis)] text-white"
                  : "text-[var(--color-text-dim)] hover:text-[var(--color-text)]"
              }`}
            >
              {label}
            </button>
          ))}
        </div>
      </Row>
      <CheckRow label="Auto-approve tool permissions" checked={agy.autoApprove} onChange={(v) => set({ autoApprove: v })} />
      <CheckRow label="Terminal sandbox" checked={agy.sandbox} onChange={(v) => set({ sandbox: v })} />
      <div className="text-[10px] text-[var(--color-text-dim)] leading-relaxed">
        <code>--mode</code>, <code>--dangerously-skip-permissions</code> and <code>--sandbox</code>. Saved leaves the
        mode to the one chosen in agy's own <code>/config</code>. Plan mode still waits for you to review its plan with
        permissions skipped: the flag only answers tool prompts. Applies to sessions started after the change.
      </div>
      <Row label="Binary">
        <input
          type="text"
          value={draft}
          placeholder={binary?.overridden ? "" : (binary?.path ?? "agy")}
          spellCheck={false}
          data-esc-local
          onChange={(e) => setDraft(e.target.value)}
          onBlur={commit}
          onKeyDown={(e) => {
            if (e.key === "Enter") commit();
            if (e.key === "Escape") {
              // Reverts the field; the dialog stays open.
              e.stopPropagation();
              setDraft(agy.binaryPath);
            }
          }}
          className="text-xs bg-[var(--color-bg)] text-[var(--color-text)] border border-[var(--color-border)] rounded px-1.5 py-1 w-52 outline-none focus:border-[var(--color-accent)]"
        />
      </Row>
      <div className="flex items-center justify-between gap-2 text-[10px] leading-relaxed">
        {binary?.error ? (
          <span className="text-[var(--color-error)]">{binary.error}</span>
        ) : binary?.path ? (
          <span className="text-[var(--color-text-dim)] truncate" title={binary.path}>
            {binary.overridden ? `✓ Using ${binary.path}` : `Auto-detected: ${binary.path}`}
          </span>
        ) : (
          <span className="text-[var(--color-text-dim)]">Looking for agy…</span>
        )}
        {agy.binaryPath && (
          <button
            onClick={() => set({ binaryPath: "" })}
            className="shrink-0 text-[var(--color-text-dim)] hover:text-[var(--color-accent)]"
          >
            Reset
          </button>
        )}
      </div>
    </>
  );
}
