import { useEffect, useRef, useState, type Dispatch, type SetStateAction } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { SessionTab } from "../lib/sessionTab";
import type { SidebarTab } from "../components/sidebar/SidebarTabs";
import type { SessionTarget } from "./useSessionTarget";

/** The view a window opens on: what it showed before `make dev`'s relaunch, else the launch default tab. */
export function useDevRestore({
  target,
  setTarget,
  sidebarTab,
  setSidebarTab,
  setActiveTab,
  configLoaded,
  defaultTab,
}: {
  target: SessionTarget | null;
  setTarget: Dispatch<SetStateAction<SessionTarget | null>>;
  sidebarTab: SidebarTab;
  setSidebarTab: Dispatch<SetStateAction<SidebarTab>>;
  setActiveTab: Dispatch<SetStateAction<SessionTab>>;
  configLoaded: boolean;
  defaultTab: SessionTab;
}) {
  // Apply the launch-only default tab once the real config has loaded.
  const didInitTab = useRef(false);

  // `make dev`'s Rebuild & Relaunch: reopen what this window showed before the
  // relaunch. Restored windows stay on Manager — landing on Terminal would
  // spawn `claude --resume` unasked — so the launch default tab is skipped.
  const [devRestore, setDevRestore] = useState<{ checked: boolean; available: boolean }>({
    checked: false,
    available: false,
  });
  useEffect(() => {
    invoke<{
      available: boolean;
      view: { target: typeof target; sidebarTab: typeof sidebarTab } | null;
    }>("dev_take_view")
      .then(({ available, view }) => {
        if (view) {
          didInitTab.current = true;
          setTarget(view.target);
          setSidebarTab(view.sidebarTab);
        }
        setDevRestore({ checked: true, available });
      })
      .catch(() => setDevRestore({ checked: true, available: false }));
  }, []);
  useEffect(() => {
    if (!devRestore.available) return;
    const view = {
      // A pending tab's process ends with the relaunch, and there is no conversation to reopen.
      target: target && !target.sessionId.startsWith("pending:") && {
        sessionId: target.sessionId,
        filePath: target.filePath,
        projectLabel: target.projectLabel,
        cwd: target.cwd,
        provider: target.provider,
      },
      sidebarTab,
    };
    invoke("dev_set_view", { view }).catch(() => {});
    // eslint-disable-next-line react-hooks/exhaustive-deps -- a scroll jump isn't view state
  }, [devRestore.available, target?.sessionId, target?.filePath, target?.projectLabel, target?.cwd, target?.provider, sidebarTab]);

  useEffect(() => {
    if (configLoaded && devRestore.checked && !didInitTab.current) {
      didInitTab.current = true;
      setActiveTab(defaultTab);
    }
  }, [configLoaded, devRestore.checked, defaultTab]);
}
