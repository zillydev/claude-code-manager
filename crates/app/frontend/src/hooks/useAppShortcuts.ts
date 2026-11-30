import { useEffect, useRef, type Dispatch, type SetStateAction } from "react";
import { nextMode } from "../lib/appearance";
import type { SessionTab } from "../lib/sessionTab";
import type { SidebarTab } from "../components/sidebar/SidebarTabs";
import type { useConfig } from "./useConfig";

/** The window's ⌘ shortcuts: the Manager/Terminal toggle, the sidebar and its tabs, Settings and appearance. */
export function useAppShortcuts({
  modeId,
  onTerminal,
  setMode,
  collapsed,
  setConfig,
  openFindTab,
  showSidebarTab,
  setActiveTab,
  setSettingsOpen,
}: {
  modeId: string;
  onTerminal: boolean;
  setMode: (id: string) => void;
  collapsed: boolean;
  setConfig: ReturnType<typeof useConfig>["setConfig"];
  openFindTab: (q: string | null) => void;
  showSidebarTab: (t: Exclude<SidebarTab, "find">) => void;
  setActiveTab: Dispatch<SetStateAction<SessionTab>>;
  setSettingsOpen: Dispatch<SetStateAction<boolean>>;
}) {
  // Read by the shortcut handler, which subscribes once.
  const modeKeyRef = useRef({ modeId, onTerminal });
  modeKeyRef.current = { modeId, onTerminal };

  // Cmd+E toggles Manager ↔ Terminal; Cmd+B toggles the sidebar; Cmd+, opens
  // Settings (the macOS Preferences shortcut); Cmd+1/2/3 pick the sidebar tab
  // (Sessions / Bookmarks / Find). Cmd (not Ctrl) so they never
  // collide with the terminal — Ctrl+E/Ctrl+B are line-editing keys in
  // claude/shells. Capture phase so it beats xterm when the terminal is focused.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      // ⌘⇧F — global find tab. Checked before the no-shift guard below.
      if (e.metaKey && e.shiftKey && !e.ctrlKey && !e.altKey && e.key.toLowerCase() === "f") {
        e.preventDefault();
        e.stopPropagation();
        openFindTab(null);
        return;
      }
      // ⌘⇧D — next appearance mode, while the transcript is showing.
      if (e.metaKey && e.shiftKey && !e.ctrlKey && !e.altKey && e.key.toLowerCase() === "d") {
        if (modeKeyRef.current.onTerminal) return;
        e.preventDefault();
        e.stopPropagation();
        setMode(nextMode(modeKeyRef.current.modeId).id);
        return;
      }
      if (!e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
      const k = e.key.toLowerCase();
      if (k === "e") {
        e.preventDefault();
        e.stopPropagation();
        setActiveTab((t) => (t === "manager" ? "terminal" : "manager"));
      } else if (k === "b") {
        e.preventDefault();
        e.stopPropagation();
        setConfig({ ui: { sidebarCollapsed: !collapsed } });
      } else if (k === ",") {
        e.preventDefault();
        e.stopPropagation();
        setSettingsOpen(true);
      } else if (k === "1" || k === "2" || k === "3" || k === "4") {
        e.preventDefault();
        e.stopPropagation();
        if (k === "1") showSidebarTab("sessions");
        else if (k === "2") showSidebarTab("bookmarks");
        else if (k === "4") showSidebarTab("open");
        else openFindTab(null);
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [collapsed, setConfig, openFindTab, showSidebarTab, setMode]);
}
