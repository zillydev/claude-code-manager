import type { MouseEvent, ReactNode } from "react";
import { useBackdropDismiss } from "../../hooks/useBackdropDismiss";
import { useEscape } from "../../lib/escStack";
import { keepNativeMenuToFields } from "../../lib/nativeMenu";

const TINT = {
  faint: "bg-black/30",
  dim: "bg-black/50",
  dark: "bg-black/80",
} as const;

/** A full-window overlay with its content centred: it closes on a click pressed and released on the backdrop
 *  (never at the end of a drag from inside) and on Esc while it is the innermost overlay. */
export default function Modal({
  onClose,
  children,
  tint = "dim",
  holdFocus = false,
  className = "",
}: {
  onClose: () => void;
  children: ReactNode;
  tint?: keyof typeof TINT;
  /** A press on the backdrop leaves the keyboard where it is, for an overlay that holds it until it closes. */
  holdFocus?: boolean;
  className?: string;
}) {
  useEscape(onClose);
  const dismiss = useBackdropDismiss(onClose);
  return (
    <div
      className={`fixed inset-0 z-[var(--z-modal)] flex items-center justify-center ${TINT[tint]} ${className}`}
      onMouseDown={(e) => {
        dismiss.onMouseDown(e);
        if (holdFocus && e.target === e.currentTarget) e.preventDefault();
      }}
      onMouseUp={dismiss.onMouseUp}
      // React bubbles a click or right-click through the tree it was rendered in, portal or not, so a turn's menu
      // would open over an image viewer; stopped here they never reach the window either, so its menu rule runs here.
      onClick={(e: MouseEvent) => {
        dismiss.onClick(e);
        e.stopPropagation();
      }}
      onContextMenu={(e) => {
        keepNativeMenuToFields(e);
        e.stopPropagation();
      }}
    >
      {children}
    </div>
  );
}
