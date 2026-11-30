import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import Spinner from "./Spinner";
import { useConfig } from "../hooks/useConfig";
import { resolveFont } from "../lib/config";
import { terminalTheme } from "../lib/terminalTheme";
import { subscribe } from "../lib/unlisten";
import { debounce } from "../lib/time";
import { providerCliName } from "../lib/provider";
import { onHostClosing, type Blocked, type HostKind } from "../lib/terminalBlock";
import { chatIdle, terminalFocus } from "../lib/terminalFocus";
import { chatStore } from "../lib/chatStore";
import type { Provider } from "../types";

function b64ToBytes(b64: string): Uint8Array {
  const s = atob(b64);
  const a = new Uint8Array(s.length);
  for (let i = 0; i < s.length; i++) a[i] = s.charCodeAt(i);
  return a;
}

type OpenStatus = "started" | "reused" | "busy" | "external_lock" | "closing";

/** The tab turned out to run a conversation another tab already runs. */
type Conflict = { conflictId: string; existingOwner: string };

export default function TerminalView({
  sessionId,
  filePath,
  active,
  cwd,
  provider,
  onStatus,
  onTakeOver,
  onOpenSessionId,
}: {
  sessionId: string;
  filePath: string;
  active: boolean;
  cwd?: string;
  provider: Provider;
  onStatus?: (s: "live" | "exited" | "busy") => void;
  /** Stop this session's terminal wherever it runs, so this window can take it. */
  onTakeOver?: () => void;
  onOpenSessionId?: (sessionId: string) => void;
}) {
  const viewRef = useRef<HTMLDivElement>(null);
  const hostRef = useRef<HTMLDivElement>(null);
  const termRef = useRef<Terminal | null>(null);
  const fitRef = useRef<FitAddon | null>(null);
  const [exited, setExited] = useState(false);
  const [started, setStarted] = useState(false);
  const [blocked, setBlocked] = useState<Blocked | null>(null);
  const [conflict, setConflict] = useState<Conflict | null>(null);
  // Bumped only when the tab is shown or its own open answers: focus never moves under someone typing.
  const [focusAsk, setFocusAsk] = useState(0);
  const activeRef = useRef(active);
  activeRef.current = active;
  const askFocus = useCallback(() => {
    if (activeRef.current) setFocusAsk((n) => n + 1);
  }, []);
  const blockedRef = useRef(false);
  blockedRef.current = blocked !== null;
  const chatHere = blocked?.kind === "busy" && blocked.host === "chat" && blocked.owner === getCurrentWebviewWindow().label;
  // A chat host ending frees the session; only someone looking at this tab wants the TUI started for it.
  const retakeRef = useRef(true);
  retakeRef.current = !(chatHere || (blocked?.kind === "closing" && blocked.host === "chat")) || active;
  // Latest onStatus without re-subscribing the terminal-exit listener/effects.
  const onStatusRef = useRef(onStatus);
  onStatusRef.current = onStatus;
  // The session can change under a mounted view (a pending agy tab binds to its conversation); the xterm and
  // its PTY must not, so everything that outlives a render reads these instead of the props.
  const target = useRef({ sessionId, filePath, cwd, provider });
  target.current = { sessionId, filePath, cwd, provider };
  // The PTY this view talks to. Minted before each open, so output sent before the reply is already ours.
  const ptyKeyRef = useRef<string>("");
  const repaintRef = useRef(false);

  // (Re)attempt to take the session's PTY: spawn if free, show why not otherwise. Shared by first activation,
  // Restart, "Check again" / "Open anyway", and the "terminal-released" retry.
  const openPty = useCallback(async (force = false) => {
    const t = termRef.current;
    if (!t) return;
    const proposed = crypto.randomUUID();
    ptyKeyRef.current = proposed;
    const { sessionId: sid, filePath: fp, cwd: c, provider: p } = target.current;
    try {
      const res = await invoke<{ status: OpenStatus; pty_key: string | null; owner: string | null; host: HostKind | null }>("terminal_open", {
        sessionId: sid,
        filePath: fp,
        rows: t.rows,
        cols: t.cols,
        newCwd: c ?? null,
        provider: p,
        ptyKey: proposed,
        force,
      });
      if (res.status === "started" || res.status === "reused") {
        ptyKeyRef.current = res.pty_key ?? proposed;
        setBlocked(null);
        setExited(false);
        onStatusRef.current?.("live");
        if (res.status === "reused") {
          // Its CLI painted before this xterm existed and repaints only when the size it reads changes: narrow it a
          // column now, and the terminal-output handler restores the size once the narrow repaint arrives.
          repaintRef.current = true;
          invoke("terminal_resize", { ptyKey: ptyKeyRef.current, rows: t.rows, cols: t.cols > 1 ? t.cols - 1 : t.cols + 1 }).catch(() => {});
        }
        return;
      }
      ptyKeyRef.current = "";
      setBlocked(
        res.status === "busy"
          ? { kind: "busy", owner: res.owner, host: res.host }
          : res.status === "external_lock"
            ? { kind: "external" }
            : { kind: "closing", host: res.host },
      );
      if (res.status === "busy") onStatusRef.current?.("busy");
    } catch (err) {
      ptyKeyRef.current = "";
      t.write(`\r\n\x1b[31m[failed to start: ${err}]\x1b[0m\r\n`);
      setStarted(true);
    }
  }, []);
  const openPtyRef = useRef(openPty);
  openPtyRef.current = openPty;
  const input = (data: string) => {
    if (ptyKeyRef.current) invoke("terminal_input", { ptyKey: ptyKeyRef.current, data }).catch(() => {});
  };
  const resize = (t: Terminal) => {
    if (ptyKeyRef.current) invoke("terminal_resize", { ptyKey: ptyKeyRef.current, rows: t.rows, cols: t.cols }).catch(() => {});
  };
  const inputRef = useRef(input);
  inputRef.current = input;
  const resizeRef = useRef(resize);
  resizeRef.current = resize;
  // Configurable mono font. Read via a ref at terminal creation (so a font change
  // doesn't recreate/kill the terminal); a separate effect updates it live.
  const { config, resolvedTheme } = useConfig();
  const monoFont = resolveFont(config.typography.monoFont, "mono");
  const monoRef = useRef(monoFont);
  monoRef.current = monoFont;
  // xterm renders to a canvas and can't read the `--color-*` variables, so the
  // palette is handed to it explicitly here and re-pushed by the effect below.
  const theme = terminalTheme(resolvedTheme);
  const themeRef = useRef(theme);
  themeRef.current = theme;
  // Resolves once the terminal-output/exit listeners are attached. terminal_open
  // (which spawns the CLI) awaits this so its first paint can't be emitted
  // before we're listening — otherwise it's lost and the pane sticks on "Starting".
  const listenersReady = useRef<Promise<void> | null>(null);
  const listenersReadyResolve = useRef<(() => void) | null>(null);

  useEffect(() => {
    const host = hostRef.current;
    if (!host) return;
    const term = new Terminal({
      fontSize: 13,
      fontFamily: monoRef.current,
      theme: themeRef.current,
    });
    const fit = new FitAddon();
    term.loadAddon(fit);

    // macOS line-editing keys: xterm doesn't forward Cmd-modified keys to the
    // PTY (and the webview may grab ⌘←/⌫ as browser nav), so map them to the
    // readline control sequences the CLIs and shells understand. Returning false tells
    // xterm not to process the event (we sent it ourselves).
    term.attachCustomKeyEventHandler((e) => {
      if (e.type !== "keydown") return true;
      // Shift+Enter → insert a newline, not submit. xterm.js encodes a bare CR
      // for both Enter and Shift+Enter (the Shift is only disambiguated under the
      // kitty/modifyOtherKeys protocols, which this embed doesn't negotiate), so
      // the CLI can't tell them apart and submits. Emit ESC+CR — the Meta/Option+
      // Enter sequence both claude and agy take as a newline.
      if (e.key === "Enter" && e.shiftKey && !e.metaKey && !e.ctrlKey && !e.altKey) {
        e.preventDefault();
        inputRef.current("\x1b\r");
        return false;
      }
      if (e.metaKey && !e.ctrlKey && !e.altKey && !e.shiftKey) {
        const seq =
          e.key === "ArrowLeft"
            ? "\x01" // ⌘← → beginning of line (Ctrl-A)
            : e.key === "ArrowRight"
              ? "\x05" // ⌘→ → end of line (Ctrl-E)
              : e.key === "Backspace"
                ? "\x15" // ⌘⌫ → delete to beginning of line (Ctrl-U)
                : null;
        if (seq) {
          e.preventDefault();
          inputRef.current(seq);
          return false;
        }
      }
      return true;
    });
    // NB: term.open() is deferred to the activation effect. Opening while the
    // host is hidden (display:none → 0-size) makes xterm measure the character
    // cell at 0, so fit() can never compute correct columns afterward — the
    // cause of the "narrow terminal" for a session first opened on the Manager
    // tab. We open only once the pane is actually visible.
    termRef.current = term;
    fitRef.current = fit;

    listenersReady.current = new Promise<void>((resolve) => {
      listenersReadyResolve.current = resolve;
    });

    const subs = [
      subscribe<{ ptyKey: string; data: string }>(
        "terminal-output",
        (e) => {
          if (e.payload.ptyKey === ptyKeyRef.current) {
            term.write(b64ToBytes(e.payload.data));
            setStarted(true);
            if (repaintRef.current) {
              repaintRef.current = false;
              resizeRef.current(term);
            }
          }
        },
        "window",
      ),
      subscribe<{ ptyKey: string }>(
        "terminal-exit",
        (e) => {
          if (e.payload.ptyKey === ptyKeyRef.current) {
            term.write("\r\n\x1b[2m[process exited]\x1b[0m\r\n");
            setExited(true);
            setConflict(null);
            onStatusRef.current?.("exited");
          }
        },
        "window",
      ),
      subscribe<{ sessionId: string; host: HostKind }>(
        "terminal-closing",
        (e) => {
          if (e.payload.sessionId === target.current.sessionId) setBlocked((b) => onHostClosing(b, e.payload.host));
        },
        "window",
      ),
      // The session's PTY is gone, whoever owned it. If we're blocked on it, retry the open to take it over.
      subscribe<{ sessionId: string }>(
        "terminal-released",
        (e) => {
          if (e.payload.sessionId !== target.current.sessionId || !blockedRef.current) return;
          if (retakeRef.current) {
            void openPtyRef.current().then(askFocus);
          } else {
            setBlocked(null);
            setExited(true);
            onStatusRef.current?.("exited");
          }
        },
        "window",
      ),
      subscribe<{ ptyKey: string; conflictId: string; existingOwner: string }>(
        "terminal-bind-conflict",
        (e) => {
          if (e.payload.ptyKey === ptyKeyRef.current) setConflict(e.payload);
        },
        "window",
      ),
    ];
    // Listeners are now live — let terminal_open proceed to spawn.
    Promise.all(subs.map((s) => s.ready)).then(() => listenersReadyResolve.current?.());
    // NB: terminal_open is deferred to the activation effect below, so the PTY
    // is spawned only once the host is visible and correctly sized.

    const onData = term.onData((d) => {
      if (blockedRef.current) return;
      inputRef.current(d);
    });

    // A window drag fires this dozens of times — resize once it settles so the CLI gets a single clean
    // SIGWINCH to repaint at the final size.
    const settle = debounce(120, () => {
      try {
        fit.fit();
        resizeRef.current(term);
      } catch {
        /* ignore */
      }
    });
    const ro = new ResizeObserver(() => {
      // Skip while hidden (display:none → 0-size) so we never fit to a tiny size.
      if (host.clientWidth === 0 || host.clientHeight === 0) return;
      // A blocked window must not resize the owner's PTY.
      if (blockedRef.current) return;
      settle();
    });
    ro.observe(host);

    return () => {
      subs.forEach((s) => s.off());
      onData.dispose();
      ro.disconnect();
      settle.cancel();
      term.dispose();
    };
  }, []);

  // Apply a mono-font change to the live terminal (cell size changes → refit + resize).
  useEffect(() => {
    const t = termRef.current;
    if (!t) return;
    t.options.fontFamily = monoFont;
    try {
      fitRef.current?.fit();
      resizeRef.current(t);
    } catch {
      /* ignore */
    }
  }, [monoFont]);

  // Apply a theme change to the live terminal. No refit: colours don't change
  // cell size. Keyed on the RESOLVED theme so an OS light/dark flip lands too.
  useEffect(() => {
    const t = termRef.current;
    if (!t) return;
    t.options.theme = terminalTheme(resolvedTheme);
  }, [resolvedTheme]);

  // The terminal last opened into the host. StrictMode's remount swaps in a fresh one, which must open too.
  const openedRef = useRef<Terminal | null>(null);
  // On first activation (pane visible): open the xterm into the host, fit, and spawn (or take) the PTY at that
  // size. Effects run after the commit that shows the pane, so the host is laid out when xterm measures its cell.
  // On later activations refit and resize.
  useEffect(() => {
    if (!active) return;
    const t = termRef.current;
    const f = fitRef.current;
    const host = hostRef.current;
    if (!t || !f || !host) return;
    if (openedRef.current !== t) {
      openedRef.current = t;
      t.open(host);
      try {
        f.fit();
      } catch {
        /* ignore */
      }
      // Wait until the output/exit listeners are attached before spawning, so
      // the CLI's first paint is never emitted into the void.
      const ready = listenersReady.current;
      void (async () => {
        await ready;
        // Disposed meanwhile (StrictMode's remount): its replacement spawns the PTY.
        if (termRef.current !== t) return;
        await openPtyRef.current();
        setFocusAsk((n) => n + 1);
      })();
      return;
    }
    try {
      f.fit();
    } catch {
      /* ignore */
    }
    resizeRef.current(t);
    setFocusAsk((n) => n + 1);
  }, [active]);

  // The view's first safe button when no terminal runs, so ⌘E then Enter reaches it; otherwise the terminal.
  useLayoutEffect(() => {
    if (focusAsk === 0) return;
    const to = terminalFocus({ blocked, exited, chatHere, chatIdle: chatIdle(chatStore.getState(target.current.sessionId)) });
    if (to === "terminal") termRef.current?.focus();
    else viewRef.current?.querySelector<HTMLElement>(`[data-terminal-${to}]`)?.focus();
  }, [focusAsk]);

  const restart = () => {
    const t = termRef.current;
    if (!t) return;
    t.clear();
    setStarted(false);
    void openPty().then(askFocus);
  };

  const cli = providerCliName(provider);
  const conflictElsewhere = conflict && conflict.existingOwner !== getCurrentWebviewWindow().label;
  return (
    <div ref={viewRef} className="relative h-full w-full flex-col" style={{ display: active ? "flex" : "none" }}>
      {/* In the flow above the xterm, which refits below it, so the banner hides none of its lines. */}
      {conflict && (
        <div className="shrink-0 flex items-center gap-3 px-3 py-2 text-xs bg-[var(--color-surface)] border-b border-[var(--color-error)] text-[var(--color-text)]">
          <span className="flex-1">
            This tab resumed a conversation another tab already runs. Two {cli} processes writing one session can lose
            its steps.
          </span>
          <button
            onClick={() => invoke("terminal_close", { ptyKey: ptyKeyRef.current }).catch(() => {})}
            className="px-2 py-1 rounded bg-[var(--color-accent-emphasis)] text-white"
          >
            Close this tab
          </button>
          <button
            onClick={() =>
              conflictElsewhere
                ? invoke("focus_window", { label: conflict.existingOwner }).catch(() => {})
                : onOpenSessionId?.(conflict.conflictId)
            }
            className="px-2 py-1 rounded border border-[var(--color-border)] hover:border-[var(--color-accent)]"
          >
            Switch to existing tab
          </button>
        </div>
      )}
      <div ref={hostRef} className="flex-1 min-h-0 w-full" />
      {!started && !exited && !blocked && (
        <div className="absolute inset-0 flex flex-col items-center justify-center gap-2 text-[var(--color-text-dim)] pointer-events-none">
          <Spinner size="md" />
          <span className="text-sm">Starting {cli}…</span>
        </div>
      )}
      {blocked?.kind === "busy" && (
        <div className="absolute inset-0 flex flex-col items-center justify-center gap-3 px-6 text-center text-[var(--color-text-dim)]">
          <span className="text-sm">
            {chatHere ? "This session is live in chat in this window." : "This session is already open in another window."}
          </span>
          <div className="flex items-center gap-2">
            {blocked.owner && !chatHere && (
              <button
                data-terminal-switch
                onClick={() => invoke("focus_window", { label: blocked.owner }).catch(() => {})}
                className="px-3 py-1 rounded bg-[var(--color-accent-emphasis)] text-white text-xs"
              >
                Switch to it
              </button>
            )}
            {/* Closing its terminal frees the session; the `terminal-released` listener above retakes it here. */}
            <button
              data-terminal-take-over
              onClick={() => onTakeOver?.()}
              title={chatHere ? "End the chat and run it in this terminal" : "Stop it in that window and run it here"}
              className="px-3 py-1 rounded border border-[var(--color-border)] text-xs hover:text-[var(--color-text)] hover:border-[var(--color-accent)]"
            >
              Open here instead
            </button>
          </div>
        </div>
      )}
      {blocked?.kind === "external" && (
        <div className="absolute inset-0 flex flex-col items-center justify-center gap-3 px-6 text-center text-[var(--color-text-dim)]">
          <span className="text-sm">An agy outside this app has this session open.</span>
          <span className="text-xs max-w-sm">
            Two agy processes on one conversation can each lose the other's steps. Close it there, or open it here
            anyway.
          </span>
          <div className="flex items-center gap-2">
            <button
              onClick={() => void openPty(false)}
              className="px-3 py-1 rounded bg-[var(--color-accent-emphasis)] text-white text-xs"
            >
              Check again
            </button>
            <button
              onClick={() => void openPty(true)}
              className="px-3 py-1 rounded border border-[var(--color-border)] text-xs hover:text-[var(--color-text)] hover:border-[var(--color-accent)]"
            >
              Open anyway
            </button>
          </div>
        </div>
      )}
      {blocked?.kind === "closing" && (
        <div className="absolute inset-0 flex flex-col items-center justify-center gap-2 text-[var(--color-text-dim)] pointer-events-none">
          <Spinner size="md" />
          <span className="text-sm">Waiting for the last {cli} to exit…</span>
        </div>
      )}
      {exited && (
        <button
          data-terminal-restart
          onClick={restart}
          className="absolute top-2 right-2 px-3 py-1 rounded bg-[var(--color-accent-emphasis)] text-white text-xs"
        >
          Restart
        </button>
      )}
    </div>
  );
}
