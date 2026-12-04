import { useState, useRef, useEffect, useLayoutEffect, useCallback, type ReactNode } from "react";
import { onEscape } from "../lib/escStack";
import { menuShift, menuSide, type MenuSide } from "../lib/menuSide";

/** What would cut the menu off: the nearest ancestor that clips (the sessions list, the main pane), else the window. */
function clipperOf(el: HTMLElement | null): { top: number; bottom: number; left: number; right: number } {
  for (let p = el?.parentElement; p; p = p.parentElement) {
    const style = getComputedStyle(p);
    if (style.overflowY !== "visible" || style.overflowX !== "visible") {
      const r = p.getBoundingClientRect();
      return { top: r.top, bottom: r.bottom, left: r.left, right: r.right };
    }
  }
  return { top: 0, bottom: window.innerHeight, left: 0, right: window.innerWidth };
}

/** Shared styling for a button rendered as a Dropdown menu item. */
export const menuItemClass =
  "block w-full text-left text-[11px] px-3 py-1.5 hover:bg-[var(--color-surface-hover)] disabled:opacity-50";

/** Shown only while a `group` ancestor is hovered, or while a Dropdown inside it is open: the menu is a
 *  descendant, so a hover-only `invisible` would hide it as soon as the pointer left the row. Elevates to
 *  `--z-menu` while open so `transition-opacity`'s stacking context never traps the menu under the next row. */
export const hoverRevealClass =
  "invisible opacity-0 group-hover:visible group-hover:opacity-100 has-[[aria-expanded=true]]:visible has-[[aria-expanded=true]]:opacity-100 has-[[aria-expanded=true]]:relative has-[[aria-expanded=true]]:z-[var(--z-menu)]";

/** A click-to-open menu: owns open state, closes on Esc / click-outside. The
 *  trigger is a button; `children(close)` renders the items and may call `close`.
 *  Used for the per-turn and per-session action menus. */
export default function Dropdown({
  trigger,
  title,
  align = "left",
  fullWidth = false,
  disabled = false,
  triggerClassName = "",
  onOpenChange,
  children,
}: {
  trigger: ReactNode;
  title?: string;
  align?: "left" | "right";
  /** Stretch the menu across the nearest positioned ancestor instead of
   *  anchoring it to the trigger — for menus inside a narrow container (the
   *  sidebar), where a trigger-anchored menu of fixed width spills outside it. */
  fullWidth?: boolean;
  disabled?: boolean;
  triggerClassName?: string;
  /** Observe open/close — e.g. to reset per-open state like "show archived". */
  onOpenChange?: (open: boolean) => void;
  children: (close: () => void) => ReactNode;
}) {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  // Which way this one opens, measured while it is on screen but before it is painted.
  const [side, setSide] = useState<(MenuSide & { shift: number }) | null>(null);
  useLayoutEffect(() => {
    if (!open || !triggerRef.current || !menuRef.current) {
      setSide(null);
      return;
    }
    const trigger = triggerRef.current.getBoundingClientRect();
    const bounds = clipperOf(triggerRef.current);
    const shift = fullWidth ? 0 : menuShift(menuRef.current.getBoundingClientRect(), bounds);
    setSide({ ...menuSide(trigger, menuRef.current.scrollHeight, bounds), shift });
  }, [open, fullWidth]);
  const close = useCallback(() => setOpen(false), []);
  const onOpenChangeRef = useRef(onOpenChange);
  onOpenChangeRef.current = onOpenChange;
  useEffect(() => {
    onOpenChangeRef.current?.(open);
  }, [open]);

  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      if (ref.current && !ref.current.contains(e.target as Node)) close();
    };
    window.addEventListener("mousedown", onDown);
    const offEscape = onEscape(close);
    return () => {
      window.removeEventListener("mousedown", onDown);
      offEscape();
    };
  }, [open, close]);

  return (
    // `static` under fullWidth so the menu resolves against the container
    // (the filters row), not this wrapper; `min-w-0` lets a trigger in a flex row truncate.
    <div className={fullWidth ? "static min-w-0" : "relative"} ref={ref}>
      <button
        ref={triggerRef}
        type="button"
        onClick={(e) => {
          e.stopPropagation();
          if (!disabled) setOpen((o) => !o);
        }}
        disabled={disabled}
        title={title}
        aria-haspopup="menu"
        aria-expanded={open}
        className={triggerClassName}
      >
        {trigger}
      </button>
      {open && (
        <div
          ref={menuRef}
          role="menu"
          style={{
            ...(side?.maxHeight != null ? { maxHeight: side.maxHeight, overflowY: "auto" } : {}),
            ...(side?.shift ? { translate: `${side.shift}px 0` } : {}),
          }}
          className={`absolute z-[var(--z-menu)] rounded border border-[var(--color-border)] bg-[var(--color-surface)] py-1 shadow-lg ${
            side?.up ? "bottom-full mb-1" : "top-full mt-1"
          } ${fullWidth ? "left-0 right-0" : `${align === "right" ? "right-0" : "left-0"} min-w-32`}`}
        >
          {children(close)}
        </div>
      )}
    </div>
  );
}

/** A destructive menu item that requires a second click to confirm. The confirm
 *  state lives here, so it resets whenever the menu closes (this unmounts). */
export function ConfirmMenuItem({
  label,
  confirmLabel,
  title,
  onConfirm,
  close,
}: {
  label: string;
  confirmLabel: string;
  title?: string;
  onConfirm: () => void;
  close: () => void;
}) {
  const [confirming, setConfirming] = useState(false);
  return confirming ? (
    <button
      role="menuitem"
      title={title}
      className={`${menuItemClass} text-[var(--color-error)] font-medium`}
      onClick={(e) => {
        e.stopPropagation();
        close();
        onConfirm();
      }}
    >
      {confirmLabel}
    </button>
  ) : (
    <button
      role="menuitem"
      title={title}
      className={`${menuItemClass} text-[var(--color-error)]`}
      onClick={(e) => {
        e.stopPropagation();
        setConfirming(true);
      }}
    >
      {label}
    </button>
  );
}
