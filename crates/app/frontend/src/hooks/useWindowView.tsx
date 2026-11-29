import { createContext, useCallback, useContext, useEffect, useState, type ReactNode } from "react";
import { useConfig } from "./useConfig";
import { initialWindowView, seedWindowView, toggleWindowView } from "../lib/windowView";
import { DEFAULT_MODE, modeById, type AppearanceMode } from "../lib/appearance";

interface WindowViewCtx {
  /** A frozen preset, so its identity changes only when the user switches. */
  mode: AppearanceMode;
  /** Bumps on every switch; per-part clicks are kept against it. */
  modeSeq: number;
  setMode: (id: string) => void;
}

const Ctx = createContext<WindowViewCtx>({
  mode: DEFAULT_MODE,
  modeSeq: 0,
  setMode: () => {},
});

export function useWindowView() {
  return useContext(Ctx);
}

/** This window's appearance mode. Mounted above Transcript
 *  so it survives closing and reopening sessions. */
export function WindowViewProvider({ children }: { children: ReactNode }) {
  const { config, loaded } = useConfig();
  const [view, setView] = useState(initialWindowView);

  useEffect(() => {
    setView((v) => seedWindowView(v, config, loaded));
  }, [config, loaded]);

  // No config write: a window's mode is its own, and new windows start from Settings' default.
  const setMode = useCallback((modeId: string) => {
    setView((v) => toggleWindowView(v, { modeId }));
  }, []);

  return (
    <Ctx.Provider
      value={{
        mode: modeById(view.modeId),
        modeSeq: view.modeSeq,
        setMode,
      }}
    >
      {children}
    </Ctx.Provider>
  );
}
