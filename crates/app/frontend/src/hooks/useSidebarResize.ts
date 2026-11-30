import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";
import { draggedWidth, sidebarWidthFor } from "../lib/sidebarWidth";
import type { useConfig } from "./useConfig";

const onWindowResize = (cb: () => void) => {
  window.addEventListener("resize", cb);
  return () => window.removeEventListener("resize", cb);
};

/** The sidebar's width, dragged by its handle. Mirrored locally for smooth dragging (synced from config except
 *  mid-drag) and persisted once on release. */
export function useSidebarResize(configWidth: number, setConfig: ReturnType<typeof useConfig>["setConfig"]) {
  const [sidebarWidth, setSidebarWidth] = useState(configWidth);
  const windowWidth = useSyncExternalStore(onWindowResize, () => window.innerWidth);
  const shownWidth = sidebarWidthFor(sidebarWidth, windowWidth);
  const dragging = useRef(false);
  const startX = useRef(0);
  const startW = useRef(0);
  const savedW = useRef(0);
  const widthRef = useRef(sidebarWidth);

  const onMouseDown = useCallback(
    (e: React.MouseEvent) => {
      e.preventDefault();
      dragging.current = true;
      startX.current = e.clientX;
      startW.current = shownWidth;
      savedW.current = sidebarWidth;
    },
    [shownWidth, sidebarWidth]
  );

  useEffect(() => {
    const onMouseMove = (e: MouseEvent) => {
      if (!dragging.current) return;
      const delta = e.clientX - startX.current;
      const next = draggedWidth(startW.current + delta, savedW.current, window.innerWidth);
      widthRef.current = next;
      setSidebarWidth(next);
    };
    const onMouseUp = () => {
      if (!dragging.current) return;
      dragging.current = false;
      // Persist the final width once (not on every mousemove).
      setConfig({ ui: { sidebarWidth: widthRef.current } });
    };
    window.addEventListener("mousemove", onMouseMove);
    window.addEventListener("mouseup", onMouseUp);
    return () => {
      window.removeEventListener("mousemove", onMouseMove);
      window.removeEventListener("mouseup", onMouseUp);
    };
  }, [setConfig]);

  // Mirror config width locally (initial load + cross-window), except mid-drag.
  useEffect(() => {
    if (!dragging.current) {
      setSidebarWidth(configWidth);
      widthRef.current = configWidth;
    }
  }, [configWidth]);

  return { shownWidth, onMouseDown };
}
